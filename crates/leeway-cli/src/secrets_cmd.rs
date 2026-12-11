//! `leeway secrets`: the API keys saved in Leeway and where the key that encrypts them is kept.

use clap::Subcommand;
use leeway_app::settings::KeyStore;
use leeway_secrets::{Mode, Vault};
use std::io::{IsTerminal, Read};

#[derive(Subcommand, Debug)]
pub enum SecretsCmd {
    /// Where the encryption key is kept, and whether the saved keys can be read.
    Status,
    /// The saved keys: each name and its last four characters.
    List,
    /// Save a key under NAME (the environment variable it stands for, like OPENAI_API_KEY). Typed without showing,
    /// or read from standard input when that isn't a terminal.
    Set { name: String },
    /// Remove the key saved under NAME.
    Rm { name: String },
    /// Keep the encryption key somewhere else: keychain, passphrase or file. The saved keys and sign-ins are
    /// encrypted again with a new key, and the old one is removed.
    Use { mode: String },
    /// Remove every saved key and sign-in, and the encryption key: for when they can't be read any more.
    Reset {
        /// Don't ask first.
        #[arg(long)]
        yes: bool,
    },
}

pub fn run(cmd: &SecretsCmd) -> anyhow::Result<i32> {
    let home = leeway_core::config::home();
    let vault = Vault::at(&home);
    match cmd {
        SecretsCmd::Status => {
            let st = vault.status();
            let place = match st.mode.as_deref() {
                Some("keychain") => st.keychain_name.clone(),
                Some("passphrase") => "encrypted with a passphrase".into(),
                Some("file") => format!("a key file, {}", home.join("vault.key").display()),
                Some("environment") => "LEEWAY_VAULT_KEY".into(),
                Some(other) => other.into(),
                None if st.keychain => format!("{} (from the first key saved)", st.keychain_name),
                None => "not chosen yet".into(),
            };
            println!("Encryption key: {place}");
            for p in &st.plain {
                println!("Not encrypted yet: {p}");
            }
            if let Some(p) = &st.problem {
                println!("Problem: {p}");
                return Ok(1);
            }
            Ok(0)
        }
        SecretsCmd::List => {
            let store = load(&home)?;
            if store.keys().is_empty() {
                println!("No saved keys.");
            }
            for (name, key) in store.keys() {
                let tail: String = key.chars().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect();
                println!("{name}  …{tail}");
            }
            Ok(0)
        }
        SecretsCmd::Set { name } => {
            check_name(name)?;
            let mut store = load(&home)?;
            let key = if std::io::stdin().is_terminal() {
                leeway_secrets::prompt_hidden(&format!("{name}: ")).map_err(anyhow::Error::msg)?
            } else {
                let mut s = String::new();
                std::io::stdin().read_to_string(&mut s)?;
                s
            };
            if key.trim().is_empty() {
                anyhow::bail!("no key given");
            }
            store.set(name, &key);
            store.save(&home)?;
            println!("Saved {name}.");
            Ok(0)
        }
        SecretsCmd::Rm { name } => {
            let mut store = load(&home)?;
            if !store.has(name) {
                println!("No key is saved under {name}.");
                return Ok(1);
            }
            store.set(name, "");
            store.save(&home)?;
            println!("Removed {name}.");
            Ok(0)
        }
        SecretsCmd::Use { mode } => {
            let m = Mode::parse(mode).ok_or_else(|| anyhow::anyhow!("{mode}: use keychain, passphrase or file"))?;
            vault.use_mode(m, None).map_err(anyhow::Error::msg)?;
            match m {
                Mode::Keychain => println!("The encryption key is now in {}.", leeway_secrets::keychain_name()),
                Mode::Passphrase => println!("The saved keys now open with your passphrase."),
                Mode::File => println!("The encryption key is now in {}.", home.join("vault.key").display()),
            }
            Ok(0)
        }
        SecretsCmd::Reset { yes } => {
            if !yes {
                if !std::io::stdin().is_terminal() {
                    anyhow::bail!("this removes every saved key and sign-in; add --yes to go ahead");
                }
                eprint!("Remove every saved key and sign-in? Type yes: ");
                let mut answer = String::new();
                std::io::stdin().read_line(&mut answer)?;
                if answer.trim() != "yes" {
                    println!("Nothing removed.");
                    return Ok(1);
                }
            }
            let removed = vault.reset().map_err(anyhow::Error::msg)?;
            println!("Removed {} file(s) and the encryption key.", removed.len());
            Ok(0)
        }
    }
}

fn load(home: &std::path::Path) -> anyhow::Result<KeyStore> {
    let store = KeyStore::load(home);
    if let Some(p) = &store.problem {
        anyhow::bail!("the saved keys can't be read: {p}");
    }
    Ok(store)
}

fn check_name(name: &str) -> anyhow::Result<()> {
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        anyhow::bail!("{name}: a key's name is an environment variable's name, like OPENAI_API_KEY");
    }
    Ok(())
}

/// Before a command that may run a model: encrypt keys still saved in plain files, and hand the saved keys to the
/// providers, so what is configured in Leeway wins over the environment.
pub fn load_saved_keys() {
    leeway_app::backend::migrate_secrets();
    let home = leeway_core::config::home();
    let store = KeyStore::load(&home);
    if let Some(p) = &store.problem {
        eprintln!("leeway: saved keys can't be read, so only the environment's are used: {p}");
    }
    store.apply();
}
