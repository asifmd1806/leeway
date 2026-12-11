//! Sign in with ChatGPT: use a ChatGPT plan instead of an API key, through OpenAI's flow for open-source, locally
//! run apps. `leeway login chatgpt` opens the browser, the person signs in and agrees there, and the tokens are kept
//! in `~/.leeway/auth/chatgpt.json` (owner-only). The `chatgpt` provider then calls the public Responses API with
//! them, renewing the access token as it runs out.
//!
//! The flow follows OpenAI's published steps: dynamic client registration on first sign-in (the issued client id is
//! kept for that account), a loopback redirect on 127.0.0.1, PKCE with S256, and checks of `state`, `nonce`, the ID
//! token's signature and claims, and the `chatgpt.tokens.use.direct` grant before any request.

use crate::cloud::now_secs;
use crate::{http, responses, sigv4};
use base64::Engine;
use leeway_core::provider::{Provider, ProviderError, Request, Response, StreamSink};
use leeway_core::Config;
use ring::rand::SecureRandom;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const NAME: &str = "chatgpt";
pub const DEFAULT_MODEL: &str = "gpt-6.2-sol";
/// The app's name as shown on OpenAI's consent page.
pub const APP_NAME: &str = "Leeway";
pub const SCOPE: &str = "openid profile email offline_access resource.invoke chatgpt.tokens.use.direct";
pub const DIRECT_SCOPE: &str = "chatgpt.tokens.use.direct";
pub const RESOURCE: &str = "https://api.openai.com/v1";
pub const REGISTER_CLIENT: &str = "dynamic_agent_client";
/// The port OpenAI expects for the first sign-in's redirect.
pub const REGISTER_PORT: u16 = 1455;

/// Where the sign-in and the API live. Tests point these at stand-ins.
#[derive(Clone, Debug)]
pub struct Endpoints {
    pub issuer: String,
    pub api: String,
}

impl Default for Endpoints {
    fn default() -> Self {
        Endpoints { issuer: "https://auth.openai.com".into(), api: RESOURCE.into() }
    }
}

impl Endpoints {
    fn authorize(&self) -> String {
        format!("{}/api/accounts/authorize", self.issuer)
    }
    fn token(&self) -> String {
        format!("{}/api/accounts/oauth/token", self.issuer)
    }
    fn discovery(&self) -> Result<Value, String> {
        http::get_json(&format!("{}/.well-known/openid-configuration", self.issuer), &[], 30).map_err(|e| e.to_string())
    }
}

// ------------------------------------------------------------------ storage

/// One ChatGPT account's registration and, while signed in, its tokens.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Account {
    /// The client id OpenAI issued for this account at its first sign-in.
    pub client_id: String,
    /// The account's verified identity (the ID token's `sub`).
    pub sub: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    /// Kept for the next sign-in's `id_token_hint`.
    #[serde(default)]
    pub id_token: String,
    #[serde(default)]
    pub access_token: String,
    #[serde(default)]
    pub refresh_token: String,
    /// Unix seconds.
    #[serde(default)]
    pub expires_at: u64,
    #[serde(default)]
    pub scopes: Vec<String>,
}

impl Account {
    pub fn signed_in(&self) -> bool {
        !self.access_token.is_empty() || !self.refresh_token.is_empty()
    }
    pub fn label(&self) -> &str {
        self.email.as_deref().unwrap_or(&self.sub)
    }
    fn sign_out_locally(&mut self) {
        self.access_token.clear();
        self.refresh_token.clear();
        self.expires_at = 0;
        self.scopes.clear();
    }
}

/// The contents of `chatgpt.json`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Store {
    /// This computer's stable host id, sent with every sign-in.
    #[serde(default)]
    pub host_id: String,
    /// The `sub` of the account in use.
    #[serde(default)]
    pub active: Option<String>,
    #[serde(default)]
    pub accounts: Vec<Account>,
}

pub fn default_path() -> PathBuf {
    leeway_core::config::home().join("auth").join("chatgpt.json")
}

impl Store {
    pub fn load(path: &Path) -> Result<Store, String> {
        match std::fs::read_to_string(path) {
            Ok(t) => serde_json::from_str(&t).map_err(|e| format!("{} is unreadable: {e}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Store::default()),
            Err(e) => Err(format!("could not read {}: {e}", path.display())),
        }
    }

    /// Write the file atomically, readable by its owner only.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        write_private(path, &text)
    }

    pub fn active(&self) -> Option<&Account> {
        let sub = self.active.as_ref()?;
        self.accounts.iter().find(|a| &a.sub == sub)
    }

    fn active_mut(&mut self) -> Option<&mut Account> {
        let sub = self.active.clone()?;
        self.accounts.iter_mut().find(|a| a.sub == sub)
    }

    /// An account by email or `sub`.
    pub fn find(&self, who: &str) -> Option<&Account> {
        self.accounts.iter().find(|a| a.sub == who || a.email.as_deref().is_some_and(|e| e.eq_ignore_ascii_case(who)))
    }

    fn ensure_host_id(&mut self) -> Result<bool, String> {
        if !self.host_id.is_empty() {
            return Ok(false);
        }
        let mut b = random_bytes(16)?;
        b[6] = (b[6] & 0x0f) | 0x40;
        b[8] = (b[8] & 0x3f) | 0x80;
        let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
        self.host_id = format!("urn:uuid:{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32]);
        Ok(true)
    }

    fn upsert(&mut self, a: Account) {
        self.active = Some(a.sub.clone());
        match self.accounts.iter_mut().find(|x| x.sub == a.sub && x.client_id == a.client_id) {
            Some(x) => *x = a,
            None => self.accounts.push(a),
        }
    }
}

/// Write `text` to `path` atomically, readable by its owner only (for files that hold credentials).
pub fn write_private(path: &Path, text: &str) -> Result<(), String> {
    let dir = path.parent().ok_or("no folder for the credentials file")?;
    std::fs::create_dir_all(dir).map_err(|e| format!("could not create {}: {e}", dir.display()))?;
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(&tmp).map_err(|e| format!("could not write {}: {e}", tmp.display()))?;
    f.write_all(text.as_bytes())
        .and_then(|_| f.sync_all())
        .map_err(|e| format!("could not write {}: {e}", tmp.display()))?;
    drop(f);
    std::fs::rename(&tmp, path).map_err(|e| format!("could not replace {}: {e}", path.display()))
}

/// A lock file that keeps two processes from renewing one rotating refresh token at once.
pub struct FileLock(PathBuf);

impl FileLock {
    /// Take the lock at `path`, waiting up to 20 seconds; a lock older than a minute is treated as abandoned.
    pub fn take(path: PathBuf) -> Result<FileLock, String> {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(_) => return Ok(FileLock(path)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    let stale = std::fs::metadata(&path)
                        .and_then(|m| m.modified())
                        .ok()
                        .and_then(|t| t.elapsed().ok())
                        .is_some_and(|age| age > Duration::from_secs(60));
                    if stale {
                        let _ = std::fs::remove_file(&path);
                    } else if Instant::now() > deadline {
                        return Err(format!("{} is held by another Leeway process", path.display()));
                    } else {
                        std::thread::sleep(Duration::from_millis(100));
                    }
                }
                Err(e) => return Err(format!("could not lock {}: {e}", path.display())),
            }
        }
    }
}

impl Drop for FileLock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

// ------------------------------------------------------------------ helpers

fn random_bytes(n: usize) -> Result<Vec<u8>, String> {
    let mut b = vec![0u8; n];
    ring::rand::SystemRandom::new().fill(&mut b).map_err(|_| "no randomness available".to_string())?;
    Ok(b)
}

fn b64url(b: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b)
}

/// 32 random bytes, base64url: for `state`, `nonce` and PKCE verifiers.
pub fn random_token() -> Result<String, String> {
    random_bytes(32).map(|b| b64url(&b))
}

/// The PKCE challenge for a verifier: base64url(SHA-256(verifier)), no padding.
pub fn pkce_challenge(verifier: &str) -> String {
    b64url(ring::digest::digest(&ring::digest::SHA256, verifier.as_bytes()).as_ref())
}

/// The query parameters of a request target such as `/auth/callback?code=…&state=…`.
pub fn query_params(target: &str) -> HashMap<String, String> {
    let q = target.split_once('?').map(|(_, q)| q).unwrap_or("");
    q.split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            (percent_decode(k), percent_decode(v))
        })
        .collect()
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => {
                match u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("zz"), 16) {
                    Ok(x) => {
                        out.push(x);
                        i += 2;
                    }
                    Err(_) => out.push(b'%'),
                }
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The claims of a JWT, without checking it.
pub fn jwt_claims(jwt: &str) -> Result<Value, String> {
    let part = jwt.split('.').nth(1).ok_or("not a JWT")?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(part.trim_end_matches('=')).map_err(|e| e.to_string())?;
    serde_json::from_slice(&bytes).map_err(|e| e.to_string())
}

/// Check an ID token's RS256 signature against a JWKS document and its claims; returns the claims.
pub fn verify_id_token(jwt: &str, jwks: &Value, issuer: &str, client_id: &str, nonce: &str, now: u64) -> Result<Value, String> {
    let parts: Vec<&str> = jwt.split('.').collect();
    if parts.len() != 3 {
        return Err("the ID token is not a JWT".into());
    }
    let dec = |s: &str| base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(s.trim_end_matches('=')).map_err(|e| e.to_string());
    let header: Value = serde_json::from_slice(&dec(parts[0])?).map_err(|e| e.to_string())?;
    if header["alg"] != "RS256" {
        return Err(format!("the ID token uses {}, not RS256", header["alg"]));
    }
    let kid = header["kid"].as_str();
    let keys = jwks["keys"].as_array().ok_or("the key set has no keys")?;
    let key = keys
        .iter()
        .find(|k| k["kty"] == "RSA" && (kid.is_none() || k["kid"].as_str() == kid))
        .ok_or("no published key matches the ID token")?;
    let n = dec(key["n"].as_str().ok_or("key without n")?)?;
    let e = dec(key["e"].as_str().ok_or("key without e")?)?;
    let sig = dec(parts[2])?;
    ring::signature::RsaPublicKeyComponents { n: &n, e: &e }
        .verify(&ring::signature::RSA_PKCS1_2048_8192_SHA256, format!("{}.{}", parts[0], parts[1]).as_bytes(), &sig)
        .map_err(|_| "the ID token's signature does not verify".to_string())?;
    let c: Value = serde_json::from_slice(&dec(parts[1])?).map_err(|e| e.to_string())?;
    if c["iss"] != issuer {
        return Err(format!("the ID token's issuer is {}, not {issuer}", c["iss"]));
    }
    let aud_ok = match &c["aud"] {
        Value::String(a) => a == client_id,
        Value::Array(a) => a.iter().any(|x| x == client_id),
        _ => false,
    };
    if !aud_ok {
        return Err("the ID token was issued to another client".into());
    }
    if c["exp"].as_u64().unwrap_or(0) + 60 < now {
        return Err("the ID token has expired".into());
    }
    if c["nonce"] != nonce {
        return Err("the ID token's nonce does not match this sign-in".into());
    }
    if c["sub"].as_str().unwrap_or("").is_empty() {
        return Err("the ID token names no account".into());
    }
    Ok(c)
}

// ------------------------------------------------------------------ sign-in

/// One sign-in attempt's secrets and its authorization URL.
pub struct Attempt {
    pub url: String,
    pub state: String,
    pub nonce: String,
    pub verifier: String,
    pub redirect_uri: String,
    /// The account being signed back in, if any.
    pub reauth: Option<Account>,
}

impl Attempt {
    pub fn new(ep: &Endpoints, host_id: &str, port: u16, reauth: Option<Account>) -> Result<Attempt, String> {
        let (state, nonce, verifier) = (random_token()?, random_token()?, random_token()? + &random_token()?);
        let redirect_uri = format!("http://127.0.0.1:{port}/auth/callback");
        let mut params: Vec<(&str, String)> = vec![];
        match &reauth {
            Some(a) => {
                params.push(("client_id", a.client_id.clone()));
                if !a.id_token.is_empty() {
                    params.push(("id_token_hint", a.id_token.clone()));
                }
                if let Some(e) = &a.email {
                    params.push(("login_hint", e.clone()));
                }
            }
            None => {
                params.push(("client_id", REGISTER_CLIENT.into()));
                params.push(("agent_name_hint", APP_NAME.into()));
            }
        }
        params.extend([
            ("ext_agent_host_id", host_id.to_string()),
            ("response_type", "code".into()),
            ("redirect_uri", redirect_uri.clone()),
            ("scope", SCOPE.into()),
            ("resource", RESOURCE.into()),
            ("state", state.clone()),
            ("nonce", nonce.clone()),
            ("code_challenge_method", "S256".into()),
            ("code_challenge", pkce_challenge(&verifier)),
        ]);
        let q: Vec<String> = params.iter().map(|(k, v)| format!("{k}={}", sigv4::uri_encode(v))).collect();
        Ok(Attempt { url: format!("{}?{}", ep.authorize(), q.join("&")), state, nonce, verifier, redirect_uri, reauth })
    }

    /// Check a callback's parameters; returns the code and the client id to use.
    pub fn check_callback(&self, p: &HashMap<String, String>) -> Result<(String, String), String> {
        if p.get("state") != Some(&self.state) {
            return Err("the sign-in reply did not match this attempt (state differs); nothing was saved".into());
        }
        if let Some(e) = p.get("error") {
            return Err(if e == "access_denied" {
                "sign-in was cancelled in the browser".into()
            } else {
                format!("sign-in failed: {e} {}", p.get("error_description").map(String::as_str).unwrap_or(""))
            });
        }
        let code = p.get("code").filter(|c| !c.is_empty()).ok_or("the sign-in reply has no code")?.clone();
        let given = p.get("client_id").filter(|c| !c.is_empty() && *c != REGISTER_CLIENT);
        let client_id = match &self.reauth {
            Some(a) => {
                if given.is_some_and(|g| *g != a.client_id) {
                    return Err("the sign-in reply named a different client for this account; nothing was saved".into());
                }
                a.client_id.clone()
            }
            None => given.ok_or("registration did not finish: the sign-in reply has no client id")?.clone(),
        };
        Ok((code, client_id))
    }
}

/// Wait on `listener` for the browser's redirect to `/auth/callback`; answers the browser and returns the query.
pub fn wait_for_callback(listener: &TcpListener, timeout: Duration) -> Result<HashMap<String, String>, String> {
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let deadline = Instant::now() + timeout;
    loop {
        if Instant::now() > deadline {
            return Err("timed out waiting for the browser to finish signing in".into());
        }
        let (stream, _) = match listener.accept() {
            Ok(s) => s,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
            Err(e) => return Err(e.to_string()),
        };
        let _ = stream.set_nonblocking(false);
        let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
        let mut r = BufReader::new(&stream);
        let mut line = String::new();
        if r.read_line(&mut line).is_err() {
            continue;
        }
        let target = line.split_whitespace().nth(1).unwrap_or("").to_string();
        loop {
            let mut h = String::new();
            if r.read_line(&mut h).map(|n| n == 0).unwrap_or(true) || h == "\r\n" || h == "\n" {
                break;
            }
        }
        let mut w = &stream;
        if !target.starts_with("/auth/callback") {
            let _ = w.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            continue;
        }
        let params = query_params(&target);
        let ok = params.contains_key("code") && !params.contains_key("error");
        let msg = if ok { "Signed in. You can close this tab and go back to Leeway." } else { "Sign-in did not finish. Go back to Leeway for details." };
        let page = format!("<!doctype html><meta charset=utf-8><title>Leeway</title><p style=\"font:16px system-ui;margin:3em\">{msg}</p>");
        let _ = w.write_all(
            format!("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}", page.len())
                .as_bytes(),
        );
        return Ok(params);
    }
}

fn token_error_code(e: &ProviderError) -> Option<String> {
    if let ProviderError::Http { body, .. } = e {
        let v: Value = serde_json::from_str(body).ok()?;
        return v["error"].as_str().map(str::to_string).or_else(|| v["error"]["code"].as_str().map(str::to_string));
    }
    None
}

fn scopes_of(v: &Value) -> Vec<String> {
    v["scope"].as_str().unwrap_or("").split_whitespace().map(str::to_string).collect()
}

/// Sign in: `who` names a saved account to sign back in (email or id); `new` registers another account. `open` is
/// given the URL to open in the browser. Returns the signed-in account.
pub fn login(ep: &Endpoints, path: &Path, who: Option<&str>, new: bool, open: &dyn Fn(&str), timeout: Duration) -> Result<Account, String> {
    let mut store = Store::load(path)?;
    if store.ensure_host_id()? {
        store.save(path)?;
    }
    let reauth = if new {
        None
    } else if let Some(w) = who {
        Some(store.find(w).cloned().ok_or_else(|| format!("no saved ChatGPT account {w}; use --new to add one"))?)
    } else {
        store.active().cloned()
    };
    let listener = match TcpListener::bind(("127.0.0.1", REGISTER_PORT)) {
        Ok(l) => l,
        Err(_) if reauth.is_some() => TcpListener::bind(("127.0.0.1", 0)).map_err(|e| e.to_string())?,
        Err(e) => {
            return Err(format!(
                "port {REGISTER_PORT} on 127.0.0.1 is in use ({e}); the first ChatGPT sign-in has to use it, so close what \
                 holds it and try again"
            ))
        }
    };
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let attempt = Attempt::new(ep, &store.host_id, port, reauth)?;
    open(&attempt.url);
    let params = wait_for_callback(&listener, timeout)?;
    drop(listener);
    let (code, client_id) = attempt.check_callback(&params)?;
    let form = [
        ("grant_type", "authorization_code"),
        ("client_id", client_id.as_str()),
        ("code", code.as_str()),
        ("code_verifier", attempt.verifier.as_str()),
        ("redirect_uri", attempt.redirect_uri.as_str()),
        ("resource", RESOURCE),
    ];
    let tok = http::post_form(&ep.token(), &[], &form, 60).map_err(|e| match token_error_code(&e).as_deref() {
        Some("invalid_grant") => "the sign-in code was not accepted; run the sign-in again".to_string(),
        _ => format!("exchanging the sign-in code failed: {e}"),
    })?;
    let id_token = tok["id_token"].as_str().ok_or("the token reply has no ID token")?.to_string();
    let disc = ep.discovery()?;
    let jwks_uri = disc["jwks_uri"].as_str().ok_or("OpenAI's sign-in configuration names no key set")?;
    let jwks = http::get_json(jwks_uri, &[], 30).map_err(|e| format!("fetching OpenAI's signing keys failed: {e}"))?;
    let claims = verify_id_token(&id_token, &jwks, &ep.issuer, &client_id, &attempt.nonce, now_secs())?;
    let sub = claims["sub"].as_str().unwrap_or_default().to_string();
    if let Some(a) = &attempt.reauth {
        if a.sub != sub {
            return Err(format!(
                "you signed in as a different ChatGPT account than {}; nothing was replaced. Use --new to add it",
                a.label()
            ));
        }
    }
    let scopes = scopes_of(&tok);
    if !scopes.iter().any(|s| s == DIRECT_SCOPE) {
        return Err("ChatGPT did not grant plan usage to Leeway (the chatgpt.tokens.use.direct permission), so it can't be used".into());
    }
    let account = Account {
        client_id,
        sub,
        email: claims["email"].as_str().map(str::to_string),
        id_token,
        access_token: tok["access_token"].as_str().ok_or("the token reply has no access token")?.to_string(),
        refresh_token: tok["refresh_token"].as_str().unwrap_or_default().to_string(),
        expires_at: now_secs() + tok["expires_in"].as_u64().unwrap_or(3600),
        scopes,
    };
    let mut store = Store::load(path)?;
    store.upsert(account.clone());
    store.save(path)?;
    Ok(account)
}

/// Revoke the active account's session and clear its tokens; keeps the registration for a later sign-in. Returns
/// whether OpenAI confirmed the revocation.
pub fn logout(ep: &Endpoints, path: &Path) -> Result<(String, bool), String> {
    let mut store = Store::load(path)?;
    let a = store.active().cloned().ok_or("not signed in with ChatGPT")?;
    let mut confirmed = false;
    if !a.refresh_token.is_empty() {
        if let Ok(endpoint) = ep.discovery().and_then(|d| d["revocation_endpoint"].as_str().map(str::to_string).ok_or_else(|| "no revocation endpoint".into())) {
            for attempt in 0..3 {
                let r = http::agent_for(&endpoint, Some(30), None).post(&endpoint).send_form(&[
                    ("token", a.refresh_token.as_str()),
                    ("token_type_hint", "refresh_token"),
                    ("client_id", a.client_id.as_str()),
                ]);
                match r {
                    Ok(_) => {
                        confirmed = true;
                        break;
                    }
                    Err(ureq::Error::Status(s, _)) if s < 500 => break,
                    Err(_) => std::thread::sleep(Duration::from_millis(500 << attempt)),
                }
            }
        }
    } else {
        confirmed = true;
    }
    if let Some(x) = store.active_mut() {
        x.sign_out_locally();
    }
    store.save(path)?;
    Ok((a.label().to_string(), confirmed))
}

/// Errors that mean the refresh token is spent and the person has to sign in again.
fn refresh_is_terminal(code: &str) -> bool {
    matches!(
        code,
        "invalid_grant" | "invalid_refresh_token" | "token_expired" | "refresh_token_expired" | "refresh_token_invalidated" | "refresh_token_reused"
    )
}

const SIGN_IN_AGAIN: &str = "Your ChatGPT sign-in has ended. Run `leeway login chatgpt` to sign in again.";

/// A current access token for the active account, renewed when it has less than five minutes left (or `force`).
pub fn access_token(ep: &Endpoints, path: &Path, force: bool) -> Result<String, ProviderError> {
    let other = ProviderError::Other;
    let store = Store::load(path).map_err(other)?;
    let a = store
        .active()
        .filter(|a| a.signed_in())
        .ok_or_else(|| ProviderError::Other("not signed in with ChatGPT: run `leeway login chatgpt`".into()))?;
    if !a.scopes.iter().any(|s| s == DIRECT_SCOPE) {
        return Err(ProviderError::Other("this ChatGPT sign-in does not allow plan usage; run `leeway login chatgpt` again".into()));
    }
    if !force && a.expires_at > now_secs() + 300 {
        return Ok(a.access_token.clone());
    }
    let before = a.access_token.clone();
    let _lock = FileLock::take(path.with_extension("lock")).map_err(other)?;
    // Another process may have renewed it while we waited.
    let mut store = Store::load(path).map_err(other)?;
    let a = store.active_mut().filter(|a| a.signed_in()).ok_or_else(|| ProviderError::Other(SIGN_IN_AGAIN.into()))?;
    if a.access_token != before && a.expires_at > now_secs() + 300 {
        return Ok(a.access_token.clone());
    }
    if a.refresh_token.is_empty() {
        return Err(ProviderError::Other(SIGN_IN_AGAIN.into()));
    }
    let form = [
        ("grant_type", "refresh_token"),
        ("client_id", a.client_id.as_str()),
        ("refresh_token", a.refresh_token.as_str()),
        ("resource", RESOURCE),
    ];
    match http::post_form(&ep.token(), &[], &form, 60) {
        Ok(tok) => {
            a.access_token = tok["access_token"].as_str().unwrap_or_default().to_string();
            if let Some(r) = tok["refresh_token"].as_str() {
                a.refresh_token = r.to_string();
            }
            if let Some(i) = tok["id_token"].as_str() {
                a.id_token = i.to_string();
            }
            if tok.get("scope").is_some() {
                a.scopes = scopes_of(&tok);
            }
            a.expires_at = now_secs() + tok["expires_in"].as_u64().unwrap_or(3600);
            let t = a.access_token.clone();
            store.save(path).map_err(other)?;
            Ok(t)
        }
        Err(e) => match token_error_code(&e) {
            Some(c) if refresh_is_terminal(&c) => {
                a.sign_out_locally();
                store.save(path).map_err(other)?;
                Err(ProviderError::Other(SIGN_IN_AGAIN.into()))
            }
            Some(c) if c == "invalid_client" => {
                Err(ProviderError::Other(format!("OpenAI turned down Leeway's client registration ({e}); please report this")))
            }
            _ => Err(e),
        },
    }
}

/// The models the signed-in account may use: `(slug, display name)`.
pub fn models(ep: &Endpoints, token: &str) -> Result<Vec<(String, String)>, ProviderError> {
    let v = http::get_json(&format!("{}/models", ep.api), &[("Authorization", format!("Bearer {token}"))], 30)?;
    let list = v["data"].as_array().or_else(|| v["models"].as_array()).cloned().unwrap_or_default();
    Ok(list
        .iter()
        .filter(|m| m["visibility"] == "list")
        .filter_map(|m| {
            let slug = m["slug"].as_str().or_else(|| m["id"].as_str())?;
            Some((slug.to_string(), m["display_name"].as_str().unwrap_or(slug).to_string()))
        })
        .collect())
}

/// Plan-usage errors stop the work: they are not retried, and no other way of paying is tried.
fn plan_error(e: ProviderError) -> ProviderError {
    let text = match &e {
        ProviderError::Http { body, .. } => body.clone(),
        ProviderError::Other(m) => m.clone(),
        _ => return e,
    };
    if text.contains("subscription_sharing_usage_limit_exceeded") {
        ProviderError::Other("Your ChatGPT plan's usage limit for Leeway has been reached. See ChatGPT settings, Usage.".into())
    } else if text.contains("subscription_sharing_usage_unavailable") {
        ProviderError::Other("ChatGPT plan usage is not available for this account right now.".into())
    } else if text.contains("subscription_sharing_invalid_user") {
        ProviderError::Other(format!("ChatGPT could not confirm this account ({text}). Check `leeway login status`."))
    } else {
        e
    }
}

// ------------------------------------------------------------------ provider

pub struct ChatGpt {
    ep: Endpoints,
    path: PathBuf,
}

impl ChatGpt {
    pub fn new(c: &Config) -> ChatGpt {
        let mut ep = Endpoints::default();
        if let Some(b) = &c.api_base {
            ep.api = b.trim_end_matches('/').to_string();
        }
        ChatGpt { ep, path: default_path() }
    }

    pub fn with(ep: Endpoints, path: PathBuf) -> ChatGpt {
        ChatGpt { ep, path }
    }
}

impl Provider for ChatGpt {
    fn name(&self) -> &str {
        NAME
    }

    fn complete(&self, req: &Request<'_>) -> Result<Response, ProviderError> {
        // This flow only takes streamed requests.
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let mut ignore = |_d| {};
        self.stream(req, &mut StreamSink { on_delta: &mut ignore, cancel: &cancel })
    }

    fn stream(&self, req: &Request<'_>, sink: &mut StreamSink<'_>) -> Result<Response, ProviderError> {
        let mut body = responses::request_body(req);
        body["store"] = json!(false);
        body["stream"] = json!(true);
        if let Some(o) = body.as_object_mut() {
            o.remove("max_output_tokens");
        }
        let url = format!("{}/responses", self.ep.api);
        let mut token = access_token(&self.ep, &self.path, false)?;
        for attempt in 0..2 {
            let headers = [("Authorization", format!("Bearer {token}"))];
            match responses::read_stream(&url, &headers, &body, req.config.request_timeout_s, sink) {
                Err(ProviderError::Http { status: 401, body: b, .. }) if attempt == 0 && !b.contains("subscription_sharing") => {
                    token = access_token(&self.ep, &self.path, true)?;
                }
                // Calls on a ChatGPT plan are covered by the plan, so they cost nothing per call.
                r => return r.map(|mut resp| {
                    resp.usage.cost_usd = Some(0.0);
                    resp
                }).map_err(plan_error),
            }
        }
        unreachable!("the loop returns on its second pass")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_matches_the_rfc_example() {
        // RFC 7636, appendix B.
        assert_eq!(pkce_challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
    }

    #[test]
    fn authorize_urls() {
        let ep = Endpoints::default();
        let a = Attempt::new(&ep, "urn:uuid:x", 1455, None).unwrap();
        assert!(a.url.starts_with("https://auth.openai.com/api/accounts/authorize?client_id=dynamic_agent_client&agent_name_hint=Leeway&"));
        assert!(a.url.contains("redirect_uri=http%3A%2F%2F127.0.0.1%3A1455%2Fauth%2Fcallback"));
        assert!(a.url.contains("scope=openid%20profile%20email%20offline_access%20resource.invoke%20chatgpt.tokens.use.direct"));
        assert!(a.url.contains("code_challenge_method=S256") && a.url.contains("ext_agent_host_id=urn%3Auuid%3Ax"));
        let back = Account { client_id: "oaiapp_1".into(), sub: "u".into(), email: Some("a@b.c".into()), id_token: "old".into(), ..Default::default() };
        let r = Attempt::new(&ep, "h", 5000, Some(back)).unwrap();
        assert!(r.url.contains("client_id=oaiapp_1&id_token_hint=old&login_hint=a%40b.c&"));
        assert!(!r.url.contains("agent_name_hint"));
    }

    #[test]
    fn callbacks_are_checked() {
        let a = Attempt::new(&Endpoints::default(), "h", 1455, None).unwrap();
        let p = |q: &str| query_params(&format!("/auth/callback?{q}"));
        let s = &a.state;
        assert_eq!(a.check_callback(&p(&format!("code=c&state={s}&client_id=oaiapp_9"))).unwrap(), ("c".into(), "oaiapp_9".into()));
        assert!(a.check_callback(&p(&format!("code=c&state={s}"))).is_err(), "registration needs the issued id");
        assert!(a.check_callback(&p(&format!("code=c&state={s}&client_id=dynamic_agent_client"))).is_err());
        assert!(a.check_callback(&p("code=c&state=other&client_id=x")).is_err());
        assert!(a.check_callback(&p(&format!("error=access_denied&state={s}"))).unwrap_err().contains("cancelled"));
        let back = Account { client_id: "oaiapp_1".into(), sub: "u".into(), ..Default::default() };
        let r = Attempt::new(&Endpoints::default(), "h", 1455, Some(back)).unwrap();
        let s = &r.state;
        assert_eq!(r.check_callback(&p(&format!("code=c&state={s}"))).unwrap().1, "oaiapp_1");
        assert!(r.check_callback(&p(&format!("code=c&state={s}&client_id=oaiapp_2"))).is_err());
    }

    #[test]
    fn query_decoding() {
        let q = query_params("/x?a=1%202&b=x%40y&c=+&d");
        assert_eq!(q["a"], "1 2");
        assert_eq!(q["b"], "x@y");
        assert_eq!(q["c"], " ");
        assert_eq!(q["d"], "");
    }

    #[test]
    fn store_round_trip_is_private() {
        let dir = std::env::temp_dir().join(format!("leeway-chatgpt-store-{}", std::process::id()));
        let path = dir.join("auth").join("chatgpt.json");
        let mut s = Store::default();
        assert!(s.ensure_host_id().unwrap());
        assert!(s.host_id.starts_with("urn:uuid:") && s.host_id.len() == 45);
        s.upsert(Account { client_id: "c".into(), sub: "u".into(), access_token: "t".into(), ..Default::default() });
        s.save(&path).unwrap();
        let back = Store::load(&path).unwrap();
        assert_eq!(back.active().unwrap().access_token, "t");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
