//! Passwords for SSH hosts, kept in the system's keyring (the macOS Keychain, Windows Credential Manager, or the Secret
//! Service on Linux), never in a file.
//!
//! `ssh` asks for a host's password by running a program (`SSH_ASKPASS`); Leeway names its own program there (see
//! [`leeway_host::ssh::options`]) with the host in [`leeway_host::ssh::ASKPASS_HOST`]. [`askpass_if_asked`], called
//! first thing by every Leeway program, notices that, prints the password and exits.
//!
//! Only builds with the `keyring` feature (the desktop app) keep passwords; others say they can't.

/// The keyring's service name for Leeway's entries.
const SERVICE: &str = "Leeway";

fn account(host: &str) -> String {
    format!("ssh:{}", host.to_ascii_lowercase())
}

/// Whether this build can keep passwords.
pub fn available() -> bool {
    cfg!(feature = "keyring")
}

#[cfg(feature = "keyring")]
fn entry(host: &str) -> Result<keyring::Entry, String> {
    keyring::Entry::new(SERVICE, &account(host)).map_err(|e| format!("the system keyring: {e}"))
}

/// The password kept for `host`, if any.
pub fn password(host: &str) -> Result<Option<String>, String> {
    #[cfg(feature = "keyring")]
    {
        match entry(host)?.get_password() {
            Ok(p) => Ok(Some(p)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(format!("the system keyring: {e}")),
        }
    }
    #[cfg(not(feature = "keyring"))]
    {
        let _ = (host, SERVICE, account(host));
        Ok(None)
    }
}

/// Keep `password` for `host`, or forget it (`None`).
pub fn set_password(host: &str, password: Option<&str>) -> Result<(), String> {
    #[cfg(feature = "keyring")]
    {
        let e = entry(host)?;
        match password {
            Some(p) => e
                .set_password(p)
                .map_err(|e| format!("the system keyring: {e}")),
            None => match e.delete_credential() {
                Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
                Err(e) => Err(format!("the system keyring: {e}")),
            },
        }
    }
    #[cfg(not(feature = "keyring"))]
    {
        match password {
            None => Ok(()),
            Some(_) => {
                let _ = host;
                Err("this Leeway can't keep passwords; use the desktop app, or a key".into())
            }
        }
    }
}

/// Whether `prompt`, what `ssh` shows when it asks, asks for a password (not a key's passphrase, a host key's
/// confirmation or anything else, which Leeway doesn't answer).
pub fn asks_for_password(prompt: &str) -> bool {
    let p = prompt.to_ascii_lowercase();
    p.contains("password") && !p.contains("passphrase") && !p.contains("yes/no")
}

/// The host a prompt names (`me@box's password:`, `(me@box) Password:`), if it names one.
fn prompt_host(prompt: &str) -> Option<&str> {
    let (_, rest) = prompt.rsplit_once('@')?;
    let end = rest
        .find(|c: char| c == '\'' || c == ')' || c == ':' || c.is_whitespace())
        .unwrap_or(rest.len());
    Some(&rest[..end]).filter(|h| !h.is_empty())
}

/// Whether the password kept for a host whose address is `address` may answer `prompt`: it asks for a password, and
/// when it names a host, that host. (A jump host's prompt names the jump host, which must not get this one.)
pub fn may_answer(prompt: &str, address: &str) -> bool {
    asks_for_password(prompt) && prompt_host(prompt).is_none_or(|h| h.eq_ignore_ascii_case(address))
}

/// When `ssh` started this program to ask for a password (see the module's comment): print the host's password, or
/// nothing, and exit. Otherwise return at once.
pub fn askpass_if_asked() {
    let Some(host) = std::env::var_os(leeway_host::ssh::ASKPASS_HOST) else {
        return;
    };
    if std::env::var_os("SSH_ASKPASS").is_none() {
        return;
    }
    let prompt: String = std::env::args().skip(1).collect::<Vec<_>>().join(" ");
    let host = host.to_string_lossy().to_string();
    let address = leeway_host::hosts::HostsFile::load()
        .ok()
        .and_then(|f| {
            f.get(&host)
                .map(|e| e.hostname.clone().unwrap_or_else(|| e.name.clone()))
        })
        .unwrap_or_else(|| host.clone());
    if may_answer(&prompt, &address) {
        if let Ok(Some(p)) = password(&host) {
            println!("{p}");
            std::process::exit(0);
        }
    }
    std::process::exit(1);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_password_prompts_are_answered() {
        assert!(asks_for_password("me@box's password: "));
        assert!(asks_for_password("Password:"));
        assert!(!asks_for_password(
            "Enter passphrase for key '/home/me/.ssh/id_ed25519': "
        ));
        assert!(!asks_for_password(
            "Are you sure you want to continue connecting (yes/no/[fingerprint])?"
        ));
        assert!(!asks_for_password("Verification code: "));
    }

    #[test]
    fn only_the_hosts_own_prompt_is_answered() {
        assert!(may_answer("me@10.0.0.5's password: ", "10.0.0.5"));
        assert!(may_answer("(me@box) Password: ", "box"));
        assert!(may_answer("Password: ", "box"));
        assert!(!may_answer("me@jump's password: ", "box"));
        assert!(!may_answer("(me@jump) Password: ", "box"));
    }
}
