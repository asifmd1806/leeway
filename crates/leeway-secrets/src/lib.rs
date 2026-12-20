//! Where Leeway keeps API keys and sign-ins.
//!
//! Every file that holds a credential (the keys saved in the app, `desktop-keys.json`; the ChatGPT sign-in,
//! `auth/chatgpt.json`; MCP sign-ins, `auth/mcp.json`) is written encrypted (AES-256-GCM) with one key, the data key.
//! The data key is kept in one of three places, recorded in `vault.json` beside them:
//!
//! - `keychain`: the system keychain (Keychain on macOS, Credential Manager on Windows, the Secret Service on
//!   Linux). Picked by itself the first time a credential is saved, where a keychain answers.
//! - `passphrase`: derived from a passphrase with Argon2id, for computers with no keychain (servers, containers,
//!   ssh hosts). The passphrase comes from `LEEWAY_VAULT_PASSPHRASE`, or is asked for in a terminal.
//! - `file`: `vault.key`, readable by its owner only. No better than the plain files of old versions, and only
//!   used when the person picks it.
//!
//! `LEEWAY_VAULT_KEY` (the key itself, 64 hex digits) overrides all three, for CI and other setups that hand over
//! secrets in the environment.
//!
//! Files written by older versions are plain JSON. They are still read, and [`Vault::migrate`] rewrites them
//! encrypted. Nothing here ever writes a credential in the clear.

mod files;

pub use files::{write_private, FileLock};

use base64::Engine;
use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM};
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// The credentials files under Leeway's home folder.
pub const FILES: &[&str] = &["desktop-keys.json", "auth/chatgpt.json", "auth/mcp.json"];

/// The field that marks an encrypted file.
const MARK: &str = "leeway_secret";
const AAD: &[u8] = b"leeway-secret-v1";
const KEYCHAIN_SERVICE: &str = "Leeway";

/// Where the data key is kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Keychain,
    Passphrase,
    File,
}

impl Mode {
    pub fn parse(s: &str) -> Option<Mode> {
        match s.trim().to_ascii_lowercase().as_str() {
            "keychain" => Some(Mode::Keychain),
            "passphrase" => Some(Mode::Passphrase),
            "file" => Some(Mode::File),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Keychain => "keychain",
            Mode::Passphrase => "passphrase",
            Mode::File => "file",
        }
    }
}

/// The name of this computer's keychain.
pub fn keychain_name() -> &'static str {
    if cfg!(target_os = "macos") {
        "macOS Keychain"
    } else if cfg!(windows) {
        "Windows Credential Manager"
    } else {
        "the system keyring"
    }
}

/// Argon2id settings for passphrase mode, kept with the salt so a later version can raise them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Kdf {
    salt: String,
    m_cost: u32,
    t_cost: u32,
    p_cost: u32,
}

impl Kdf {
    fn new() -> Result<Kdf, String> {
        Ok(Kdf { salt: b64(&random(16)?), m_cost: 64 * 1024, t_cost: 3, p_cost: 1 })
    }

    fn derive(&self, passphrase: &str) -> Result<Key, String> {
        let salt = unb64(&self.salt)?;
        let params = argon2::Params::new(self.m_cost, self.t_cost, self.p_cost, Some(32)).map_err(|e| e.to_string())?;
        let a = argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params);
        let mut out = [0u8; 32];
        a.hash_password_into(passphrase.as_bytes(), &salt, &mut out).map_err(|e| e.to_string())?;
        Ok(Key(out))
    }
}

/// `vault.json`: where the data key is, and a short id of it to tell a wrong key or passphrase.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Meta {
    mode: Option<Mode>,
    key_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    kdf: Option<Kdf>,
}

#[derive(Clone, PartialEq)]
struct Key([u8; 32]);

impl Key {
    fn random() -> Result<Key, String> {
        let mut k = [0u8; 32];
        k.copy_from_slice(&random(32)?);
        Ok(Key(k))
    }

    /// 16 hex digits of a hash of the key: enough to tell keys apart, nothing to rebuild one from.
    fn id(&self) -> String {
        let d = ring::digest::digest(&ring::digest::SHA256, &[b"leeway key id ".as_slice(), &self.0].concat());
        hex(&d.as_ref()[..8])
    }

    fn hex(&self) -> String {
        hex(&self.0)
    }

    fn from_text(s: &str) -> Option<Key> {
        let s = s.trim();
        let bytes = if s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit()) {
            (0..32).map(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).ok()).collect::<Option<Vec<u8>>>()?
        } else {
            base64::engine::general_purpose::STANDARD.decode(s).ok()?
        };
        (bytes.len() == 32).then(|| {
            let mut k = [0u8; 32];
            k.copy_from_slice(&bytes);
            Key(k)
        })
    }

    fn seal(&self, text: &str) -> Result<String, String> {
        let key = LessSafeKey::new(UnboundKey::new(&AES_256_GCM, &self.0).map_err(|_| "bad key")?);
        let nonce_bytes = random(12)?;
        let nonce = Nonce::try_assume_unique_for_key(&nonce_bytes).map_err(|_| "bad nonce")?;
        let mut data = text.as_bytes().to_vec();
        key.seal_in_place_append_tag(nonce, Aad::from(AAD), &mut data).map_err(|_| "could not encrypt")?;
        let env = json!({MARK: 1, "key_id": self.id(), "nonce": b64(&nonce_bytes), "data": b64(&data)});
        serde_json::to_string_pretty(&env).map_err(|e| e.to_string())
    }

    fn open(&self, env: &Value, path: &Path) -> Result<String, String> {
        let id = env.get("key_id").and_then(Value::as_str).unwrap_or("");
        if id != self.id() {
            return Err(format!("{} was saved with another key than this one", path.display()));
        }
        let nonce_bytes = unb64(env.get("nonce").and_then(Value::as_str).unwrap_or(""))?;
        let mut data = unb64(env.get("data").and_then(Value::as_str).unwrap_or(""))?;
        let key = LessSafeKey::new(UnboundKey::new(&AES_256_GCM, &self.0).map_err(|_| "bad key")?);
        let nonce =
            Nonce::try_assume_unique_for_key(&nonce_bytes).map_err(|_| format!("{} is damaged", path.display()))?;
        let plain = key
            .open_in_place(nonce, Aad::from(AAD), &mut data)
            .map_err(|_| format!("{} is damaged or was changed outside Leeway", path.display()))?;
        String::from_utf8(plain.to_vec()).map_err(|_| format!("{} is damaged", path.display()))
    }
}

/// Where saved keys are, for display.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Status {
    /// `keychain`, `passphrase`, `file` or `environment` (LEEWAY_VAULT_KEY); none before anything was saved.
    pub mode: Option<String>,
    /// The keychain answers on this computer.
    pub keychain: bool,
    /// The keychain's name here ("macOS Keychain"...).
    pub keychain_name: String,
    /// Credentials files still in the clear, from an older version.
    pub plain: Vec<String>,
    /// Why saved keys can't be read or saved, if they can't.
    pub problem: Option<String>,
}

/// The vault of one Leeway home folder.
pub struct Vault {
    home: PathBuf,
    /// Stand-in environment, for tests; None reads the real one.
    env: Option<HashMap<String, String>>,
    /// Use the system keychain (tests turn it off).
    keychain: bool,
    /// Ask for a passphrase on the terminal when one is needed and stdin is one.
    prompt: bool,
}

fn cache() -> &'static Mutex<HashMap<PathBuf, Key>> {
    static C: OnceLock<Mutex<HashMap<PathBuf, Key>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

const NO_STORE: &str = "this computer has no keychain Leeway can use. Pick where to keep saved keys: \
                        `leeway secrets use passphrase` (or set LEEWAY_VAULT_PASSPHRASE), or `leeway secrets use file`";

impl Vault {
    /// The vault of Leeway's home folder (`~/.leeway` or `$LEEWAY_HOME`).
    pub fn here() -> Vault {
        Vault::at(&leeway_core::config::home())
    }

    /// The vault of the Leeway home folder `home`.
    pub fn at(home: &Path) -> Vault {
        use std::io::IsTerminal;
        Vault { home: home.to_path_buf(), env: None, keychain: true, prompt: std::io::stdin().is_terminal() }
    }

    /// A vault in `home` that reads `env` instead of the environment and never touches the keychain (for tests).
    pub fn isolated(home: &Path, env: &[(&str, &str)]) -> Vault {
        Vault {
            home: home.to_path_buf(),
            env: Some(env.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()),
            keychain: false,
            prompt: false,
        }
    }

    pub fn home(&self) -> &Path {
        &self.home
    }

    fn env(&self, name: &str) -> Option<String> {
        match &self.env {
            Some(m) => m.get(name).cloned(),
            None => std::env::var(name).ok(),
        }
        .filter(|v| !v.trim().is_empty())
    }

    fn meta_path(&self) -> PathBuf {
        self.home.join("vault.json")
    }

    fn key_file(&self) -> PathBuf {
        self.home.join("vault.key")
    }

    fn meta(&self) -> Result<Option<Meta>, String> {
        match std::fs::read_to_string(self.meta_path()) {
            Ok(t) => serde_json::from_str(&t)
                .map(Some)
                .map_err(|e| format!("{} is unreadable: {e}", self.meta_path().display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("could not read {}: {e}", self.meta_path().display())),
        }
    }

    fn save_meta(&self, m: &Meta) -> Result<(), String> {
        write_private(&self.meta_path(), &serde_json::to_string_pretty(m).map_err(|e| e.to_string())?)
    }

    fn env_key(&self) -> Result<Option<Key>, String> {
        match self.env("LEEWAY_VAULT_KEY") {
            Some(v) => Key::from_text(&v)
                .map(Some)
                .ok_or_else(|| "LEEWAY_VAULT_KEY must be 32 bytes, as 64 hex digits or base64".into()),
            None => Ok(None),
        }
    }

    fn entry(&self) -> Result<keyring::Entry, String> {
        keyring::Entry::new(KEYCHAIN_SERVICE, &format!("data key for {}", self.home.display()))
            .map_err(|e| format!("{} is not available: {e}", keychain_name()))
    }

    /// Whether the system keychain answers here.
    pub fn keychain_available(&self) -> bool {
        self.keychain && keyring::Entry::store_status().is_ok()
    }

    fn passphrase(&self, confirm: bool) -> Result<String, String> {
        if let Some(p) = self.env("LEEWAY_VAULT_PASSPHRASE") {
            return Ok(p);
        }
        if !self.prompt {
            return Err("Leeway's saved keys are locked with a passphrase: set LEEWAY_VAULT_PASSPHRASE, or run a leeway command in a terminal to type it".into());
        }
        let p = prompt_hidden("Passphrase for Leeway's saved keys: ")?;
        if p.is_empty() {
            return Err("no passphrase given".into());
        }
        if confirm && prompt_hidden("Type it again: ")? != p {
            return Err("the two passphrases differ".into());
        }
        Ok(p)
    }

    /// The data key as `meta` says where to find it.
    fn load_key(&self, m: &Meta) -> Result<Key, String> {
        let key = match m.mode {
            Some(Mode::Keychain) => {
                if !self.keychain {
                    return Err("the keychain is turned off".into());
                }
                let text = self.entry()?.get_password().map_err(|e| match e {
                    keyring::Error::NoEntry => format!(
                        "{} no longer has the key to Leeway's saved keys, so they can't be read. `leeway secrets reset` removes them; then add them again",
                        keychain_name()
                    ),
                    e => format!("could not read the key from {}: {e}", keychain_name()),
                })?;
                Key::from_text(&text).ok_or_else(|| format!("the key in {} is damaged", keychain_name()))?
            }
            Some(Mode::File) => {
                let text = std::fs::read_to_string(self.key_file())
                    .map_err(|e| format!("could not read {}: {e}", self.key_file().display()))?;
                Key::from_text(&text).ok_or_else(|| format!("{} is damaged", self.key_file().display()))?
            }
            Some(Mode::Passphrase) => {
                let kdf = m
                    .kdf
                    .as_ref()
                    .ok_or_else(|| format!("{} has no passphrase settings", self.meta_path().display()))?;
                let k = kdf.derive(&self.passphrase(false)?)?;
                if k.id() != m.key_id {
                    return Err("wrong passphrase for Leeway's saved keys".into());
                }
                k
            }
            None => return Err(format!("{} names no place for the key", self.meta_path().display())),
        };
        if key.id() != m.key_id {
            return Err("the key found doesn't match Leeway's saved keys".into());
        }
        Ok(key)
    }

    /// Put a new data key in `mode`'s place and record it. Returns the key.
    fn make_key(&self, mode: Mode, passphrase: Option<&str>) -> Result<Key, String> {
        let (key, kdf) = match mode {
            Mode::Keychain => {
                if !self.keychain_available() {
                    return Err(format!("{} is not available on this computer", keychain_name()));
                }
                let k = Key::random()?;
                let e = self.entry()?;
                e.set_password(&k.hex())
                    .map_err(|err| format!("could not save the key in {}: {err}", keychain_name()))?;
                // Read it back: some keyrings accept a write they then can't return.
                let back =
                    e.get_password().map_err(|err| format!("{} did not keep the key: {err}", keychain_name()))?;
                if Key::from_text(&back).as_ref() != Some(&k) {
                    return Err(format!("{} did not keep the key", keychain_name()));
                }
                (k, None)
            }
            Mode::File => {
                let k = Key::random()?;
                write_private(&self.key_file(), &k.hex())?;
                (k, None)
            }
            Mode::Passphrase => {
                let p = match passphrase {
                    Some(p) if !p.is_empty() => p.to_string(),
                    _ => self.passphrase(true)?,
                };
                let kdf = Kdf::new()?;
                (kdf.derive(&p)?, Some(kdf))
            }
        };
        self.save_meta(&Meta { mode: Some(mode), key_id: key.id(), kdf })?;
        Ok(key)
    }

    /// The data key. With `create`, a vault that has none yet gets one: in the keychain where it answers, else from
    /// LEEWAY_VAULT_PASSPHRASE.
    fn key(&self, create: bool) -> Result<Key, String> {
        if let Some(k) = self.env_key()? {
            return Ok(k);
        }
        if let Some(k) = cache().lock().unwrap_or_else(|e| e.into_inner()).get(&self.home) {
            return Ok(k.clone());
        }
        let key = match self.meta()? {
            Some(m) => self.load_key(&m)?,
            None if !create => return Err("no saved keys yet".into()),
            None if self.keychain_available() => self.make_key(Mode::Keychain, None)?,
            None if self.env("LEEWAY_VAULT_PASSPHRASE").is_some() => self.make_key(Mode::Passphrase, None)?,
            None => return Err(NO_STORE.into()),
        };
        cache().lock().unwrap_or_else(|e| e.into_inner()).insert(self.home.clone(), key.clone());
        Ok(key)
    }

    fn forget_key(&self) {
        cache().lock().unwrap_or_else(|e| e.into_inner()).remove(&self.home);
    }

    /// The text of a credentials file: decrypted, or as it is for a plain file from an older version. None when the
    /// file isn't there.
    pub fn read(&self, path: &Path) -> Result<Option<String>, String> {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(format!("could not read {}: {e}", path.display())),
        };
        match sealed(&text) {
            Some(env) => Ok(Some(self.key(false)?.open(&env, path)?)),
            None => Ok(Some(text)),
        }
    }

    /// Write a credentials file, encrypted, readable by its owner only.
    pub fn write(&self, path: &Path, text: &str) -> Result<(), String> {
        let sealed = self.key(true)?.seal(text)?;
        write_private(path, &sealed)
    }

    /// Whether `path` is there and still in the clear.
    pub fn is_plain(path: &Path) -> bool {
        std::fs::read_to_string(path).is_ok_and(|t| sealed(&t).is_none())
    }

    fn files(&self) -> Vec<PathBuf> {
        FILES.iter().map(|f| self.home.join(f)).collect()
    }

    /// Rewrite the credentials files an older version left in the clear, encrypted. Each file is rewritten under
    /// its lock and read back before the plain copy is gone. Returns the files moved; a file that can't be moved
    /// yet (no key) stays as it is and is read as before.
    pub fn migrate(&self) -> Result<Vec<PathBuf>, String> {
        let mut moved = vec![];
        for path in self.files() {
            if !Self::is_plain(&path) {
                continue;
            }
            let _lock = FileLock::take(path.with_extension("lock"))?;
            let Some(text) = std::fs::read_to_string(&path).ok().filter(|t| sealed(t).is_none()) else { continue };
            self.write(&path, &text)?;
            if self.read(&path)?.as_deref() != Some(text.as_str()) {
                write_private(&path, &text)?;
                return Err(format!("{} did not read back the same, so it was left as it was", path.display()));
            }
            moved.push(path);
        }
        Ok(moved)
    }

    /// Keep the data key somewhere else: read every credentials file with the current key, make a new key in
    /// `mode`'s place, write the files again with it, then remove the old key.
    pub fn use_mode(&self, mode: Mode, passphrase: Option<&str>) -> Result<(), String> {
        let old = self.meta()?;
        let mut texts = vec![];
        let mut locks = vec![];
        for path in self.files() {
            locks.push(FileLock::take(path.with_extension("lock"))?);
            if let Some(t) = self.read(&path)? {
                texts.push((path, t));
            }
        }
        self.forget_key();
        let key = self.make_key(mode, passphrase)?;
        cache().lock().unwrap_or_else(|e| e.into_inner()).insert(self.home.clone(), key.clone());
        for (path, text) in &texts {
            write_private(path, &key.seal(text)?)?;
        }
        if let Some(old) = old.and_then(|m| m.mode) {
            self.drop_key(old, mode);
        }
        drop(locks);
        Ok(())
    }

    fn drop_key(&self, old: Mode, new: Mode) {
        if old == Mode::Keychain && new != Mode::Keychain {
            if let Ok(e) = self.entry() {
                let _ = e.delete_credential();
            }
        }
        if old == Mode::File && new != Mode::File {
            let _ = std::fs::remove_file(self.key_file());
        }
    }

    /// Remove every saved credential and the key: for when the key is gone and they can't be read any more.
    pub fn reset(&self) -> Result<Vec<PathBuf>, String> {
        let mut removed = vec![];
        for path in self.files() {
            if path.exists() {
                std::fs::remove_file(&path).map_err(|e| format!("could not remove {}: {e}", path.display()))?;
                removed.push(path);
            }
        }
        if let Some(m) = self.meta()?.and_then(|m| m.mode) {
            self.drop_key(m, Mode::Passphrase);
        }
        let _ = std::fs::remove_file(self.meta_path());
        self.forget_key();
        Ok(removed)
    }

    /// Where saved keys are and whether they can be read, without asking for a passphrase.
    pub fn status(&self) -> Status {
        let plain = self.files().into_iter().filter(|p| Self::is_plain(p)).map(|p| p.display().to_string()).collect();
        let keychain = self.keychain_available();
        let mut st = Status { mode: None, keychain, keychain_name: keychain_name().into(), plain, problem: None };
        match self.env_key() {
            Ok(Some(_)) => st.mode = Some("environment".into()),
            Err(e) => st.problem = Some(e),
            Ok(None) => match self.meta() {
                Ok(Some(m)) => {
                    st.mode = m.mode.map(|m| m.as_str().to_string());
                    let cached = cache().lock().unwrap_or_else(|e| e.into_inner()).contains_key(&self.home);
                    if !cached && m.mode != Some(Mode::Passphrase) {
                        if let Err(e) = self.key(false) {
                            st.problem = Some(e);
                        }
                    }
                }
                Ok(None) if !keychain && self.env("LEEWAY_VAULT_PASSPHRASE").is_none() => {
                    st.problem = Some(NO_STORE.into())
                }
                Ok(None) => {}
                Err(e) => st.problem = Some(e),
            },
        }
        st
    }
}

/// The encrypted form of a file's text, if it is one.
fn sealed(text: &str) -> Option<Value> {
    let v: Value = serde_json::from_str(text).ok()?;
    v.get(MARK).is_some().then_some(v)
}

/// Read a credentials file of Leeway's home folder (see [`Vault::read`]).
pub fn read(path: &Path) -> Result<Option<String>, String> {
    Vault::here().read(path)
}

/// Write a credentials file of Leeway's home folder, encrypted (see [`Vault::write`]).
pub fn write(path: &Path, text: &str) -> Result<(), String> {
    Vault::here().write(path, text)
}

fn random(n: usize) -> Result<Vec<u8>, String> {
    let mut b = vec![0u8; n];
    SystemRandom::new().fill(&mut b).map_err(|_| "no randomness available".to_string())?;
    Ok(b)
}

fn b64(b: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(b)
}

fn unb64(s: &str) -> Result<Vec<u8>, String> {
    base64::engine::general_purpose::STANDARD
        .decode(s.trim())
        .map_err(|_| "damaged data in a saved keys file".to_string())
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Read a line from the terminal without showing it.
pub fn prompt_hidden(label: &str) -> Result<String, String> {
    use std::io::{BufRead, Write};
    eprint!("{label}");
    let _ = std::io::stderr().flush();
    #[cfg(unix)]
    let restore = unsafe {
        let mut t: libc::termios = std::mem::zeroed();
        if libc::tcgetattr(0, &mut t) == 0 {
            let old = t;
            t.c_lflag &= !libc::ECHO;
            libc::tcsetattr(0, libc::TCSANOW, &t);
            Some(old)
        } else {
            None
        }
    };
    let mut line = String::new();
    let res = std::io::stdin().lock().read_line(&mut line);
    #[cfg(unix)]
    if let Some(old) = restore {
        unsafe {
            libc::tcsetattr(0, libc::TCSANOW, &old);
        }
    }
    eprintln!();
    res.map_err(|e| e.to_string())?;
    Ok(line.trim_end_matches(['\r', '\n']).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

    #[test]
    fn env_key_seals_and_opens() {
        let home = tempfile::tempdir().unwrap();
        let v = Vault::isolated(home.path(), &[("LEEWAY_VAULT_KEY", KEY)]);
        let p = home.path().join("desktop-keys.json");
        v.write(&p, r#"{"OPENAI_API_KEY":"sk-test-123"}"#).unwrap();
        let raw = std::fs::read_to_string(&p).unwrap();
        assert!(!raw.contains("sk-test-123"));
        assert!(raw.contains(MARK));
        assert_eq!(v.read(&p).unwrap().as_deref(), Some(r#"{"OPENAI_API_KEY":"sk-test-123"}"#));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
        }
        // Another key can't open it.
        let other = Vault::isolated(home.path(), &[("LEEWAY_VAULT_KEY", &"ab".repeat(32))]);
        assert!(other.read(&p).unwrap_err().contains("another key"));
    }

    #[test]
    fn no_keychain_and_nothing_chosen_is_an_error_not_a_plain_file() {
        let home = tempfile::tempdir().unwrap();
        let v = Vault::isolated(home.path(), &[]);
        let p = home.path().join("desktop-keys.json");
        let e = v.write(&p, "{}").unwrap_err();
        assert!(e.contains("leeway secrets use"), "{e}");
        assert!(!p.exists());
        assert!(v.status().problem.is_some());
    }

    #[test]
    fn file_mode_and_tamper_check() {
        let home = tempfile::tempdir().unwrap();
        let v = Vault::isolated(home.path(), &[]);
        v.use_mode(Mode::File, None).unwrap();
        let p = home.path().join("auth/mcp.json");
        v.write(&p, "{\"a\":1}").unwrap();
        v.forget_key();
        assert_eq!(v.read(&p).unwrap().as_deref(), Some("{\"a\":1}"));
        assert_eq!(v.status().mode.as_deref(), Some("file"));
        // A changed byte is caught.
        let mut env: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        let mut data = unb64(env["data"].as_str().unwrap()).unwrap();
        data[0] ^= 1;
        env["data"] = json!(b64(&data));
        std::fs::write(&p, env.to_string()).unwrap();
        assert!(v.read(&p).unwrap_err().contains("damaged"));
    }

    #[test]
    fn passphrase_mode_needs_the_right_passphrase() {
        let home = tempfile::tempdir().unwrap();
        let v = Vault::isolated(home.path(), &[("LEEWAY_VAULT_PASSPHRASE", "correct horse")]);
        let p = home.path().join("auth/chatgpt.json");
        // With only a passphrase in the environment, the first save picks passphrase mode.
        v.write(&p, "{\"accounts\":[]}").unwrap();
        assert_eq!(v.status().mode.as_deref(), Some("passphrase"));
        let meta = std::fs::read_to_string(home.path().join("vault.json")).unwrap();
        assert!(meta.contains("passphrase") && !meta.contains("correct horse"));
        let wrong = Vault::isolated(home.path(), &[("LEEWAY_VAULT_PASSPHRASE", "wrong")]);
        wrong.forget_key();
        assert!(wrong.read(&p).unwrap_err().contains("wrong passphrase"));
        let none = Vault::isolated(home.path(), &[]);
        none.forget_key();
        assert!(none.read(&p).unwrap_err().contains("LEEWAY_VAULT_PASSPHRASE"));
        let right = Vault::isolated(home.path(), &[("LEEWAY_VAULT_PASSPHRASE", "correct horse")]);
        right.forget_key();
        assert_eq!(right.read(&p).unwrap().as_deref(), Some("{\"accounts\":[]}"));
    }

    #[test]
    fn plain_files_are_read_then_migrated() {
        let home = tempfile::tempdir().unwrap();
        let keys = home.path().join("desktop-keys.json");
        std::fs::write(&keys, r#"{"ANTHROPIC_API_KEY":"sk-ant-old"}"#).unwrap();
        let v = Vault::isolated(home.path(), &[]);
        // Before a place for the key is picked, the plain file is still read, and left alone.
        assert_eq!(v.read(&keys).unwrap().as_deref(), Some(r#"{"ANTHROPIC_API_KEY":"sk-ant-old"}"#));
        assert!(v.migrate().is_err());
        assert!(Vault::is_plain(&keys));
        assert_eq!(v.status().plain.len(), 1);
        v.use_mode(Mode::File, None).unwrap();
        // use_mode rewrote it already; migrate has nothing left to do.
        assert!(!Vault::is_plain(&keys));
        assert!(v.migrate().unwrap().is_empty());
        assert!(!std::fs::read_to_string(&keys).unwrap().contains("sk-ant-old"));
        assert_eq!(v.read(&keys).unwrap().as_deref(), Some(r#"{"ANTHROPIC_API_KEY":"sk-ant-old"}"#));
    }

    #[test]
    fn migrate_with_a_key_encrypts_every_plain_file() {
        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(home.path().join("auth")).unwrap();
        std::fs::write(home.path().join("auth/mcp.json"), "{\"servers\":{}}").unwrap();
        std::fs::write(home.path().join("auth/chatgpt.json"), "{\"accounts\":[]}").unwrap();
        let v = Vault::isolated(home.path(), &[("LEEWAY_VAULT_KEY", KEY)]);
        assert_eq!(v.migrate().unwrap().len(), 2);
        assert!(v.status().plain.is_empty());
        assert_eq!(v.read(&home.path().join("auth/mcp.json")).unwrap().as_deref(), Some("{\"servers\":{}}"));
    }

    #[test]
    fn switching_places_keeps_the_files_and_drops_the_old_key() {
        let home = tempfile::tempdir().unwrap();
        let v = Vault::isolated(home.path(), &[]);
        v.use_mode(Mode::File, None).unwrap();
        let p = home.path().join("desktop-keys.json");
        v.write(&p, "{\"X\":\"y\"}").unwrap();
        v.use_mode(Mode::Passphrase, Some("pw")).unwrap();
        assert!(!home.path().join("vault.key").exists());
        let again = Vault::isolated(home.path(), &[("LEEWAY_VAULT_PASSPHRASE", "pw")]);
        again.forget_key();
        assert_eq!(again.read(&p).unwrap().as_deref(), Some("{\"X\":\"y\"}"));
        again.reset().unwrap();
        assert!(!p.exists() && !home.path().join("vault.json").exists());
    }
}
