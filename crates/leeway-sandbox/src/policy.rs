//! The sandbox policy as `config.json` keeps it (`"sandbox": {...}`), and its presets.
//!
//! Paths may use placeholders, filled in for each session by [`crate::Vars`]: `~` (the home folder), `{leeway}`
//! (Leeway's own folder, `~/.leeway`), `{workdir}` (the session's working folder), `{source_dirs}` (the project's
//! other source folders), `{session_tmp}` (the session's temporary folder, set as `TMPDIR`), `{memory}` (the memory
//! folder, when memory is on) and `{tmp}` (the system's temporary folder).

use serde::{Deserialize, Serialize};

/// Where a policy's lists come from: a preset sets them; `custom` keeps the lists as they are written.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Preset {
    /// Reads everything but secrets; writes only to the session's temporary folder; no network.
    ReadOnly,
    /// Reads everything but secrets; writes to the project's folders, temporary folders, caches and memory.
    #[default]
    Workspace,
    /// The lists below, as edited.
    Custom,
}

impl Preset {
    pub fn label(self) -> &'static str {
        match self {
            Preset::ReadOnly => "Read-only",
            Preset::Workspace => "Workspace",
            Preset::Custom => "Custom",
        }
    }
}

/// Whether commands reach the network. (An allowlist of sites comes with the network proxy.)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NetMode {
    /// No network, except Leeway's own MCP code-mode endpoint on this computer.
    Off,
    /// Any site.
    #[default]
    All,
}

/// Whether the model may ask to run one command outside the sandbox (`outside_sandbox: true`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Escape {
    /// It may ask; the permission mode decides (never in Bypass).
    #[default]
    Ask,
    /// Never.
    Never,
}

/// What happens when the sandbox is on but can't run on this computer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Unavailable {
    /// Interactive sessions ask once whether to run commands without it; Bypass and headless runs refuse.
    #[default]
    Ask,
    /// Commands are not run.
    Refuse,
}

/// Which files commands may read and change.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Files {
    /// Hidden from commands (secrets). Wins over `write`.
    pub deny_read: Vec<String>,
    /// Folders commands may change.
    pub write: Vec<String>,
    /// Kept read-only even inside `write` folders. The more specific path wins: a `write` folder inside one of
    /// these (the memory folder inside `{leeway}`) stays writable.
    pub deny_write: Vec<String>,
}

impl Default for Files {
    fn default() -> Files {
        Files::workspace()
    }
}

fn strings(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

/// Secrets no preset lets a command read.
pub const SECRETS: &[&str] = &[
    "~/.ssh",
    "~/.aws",
    "~/.gnupg",
    "~/.azure",
    "~/.config/gcloud",
    "~/.config/gh",
    "~/.kube",
    "~/.docker/config.json",
    "~/.netrc",
    "~/.npmrc",
    "~/.pypirc",
    "~/.git-credentials",
    "{leeway}/desktop-keys.json",
    "{leeway}/vault.key",
    "{leeway}/auth",
    "/var/run/docker.sock",
    "/run/docker.sock",
];

/// Kept read-only even inside writable folders: what a command could change to run code later, outside the sandbox.
pub const PROTECTED: &[&str] = &[
    "{workdir}/.git/hooks",
    "{workdir}/.git/config",
    "{workdir}/.leeway",
    "{source_dirs}/.git/hooks",
    "{source_dirs}/.git/config",
    "{leeway}",
    "~/.ssh",
    "~/.bashrc",
    "~/.bash_profile",
    "~/.bash_login",
    "~/.profile",
    "~/.zshrc",
    "~/.zshenv",
    "~/.zprofile",
    "~/.gitconfig",
    "~/.config/git",
];

impl Files {
    /// The Workspace preset's lists.
    pub fn workspace() -> Files {
        Files {
            deny_read: strings(SECRETS),
            write: strings(&[
                "{workdir}",
                "{source_dirs}",
                "{session_tmp}",
                "{memory}",
                "{tmp}",
                "~/.cache",
                "~/.npm",
                "~/.cargo/registry",
                "~/.cargo/git",
                "~/go/pkg/mod",
                "~/Library/Caches",
            ]),
            deny_write: strings(PROTECTED),
        }
    }

    /// The Read-only preset's lists.
    pub fn read_only() -> Files {
        Files { deny_read: strings(SECRETS), write: strings(&["{session_tmp}"]), deny_write: strings(PROTECTED) }
    }
}

/// The network part of the policy.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Network {
    pub mode: NetMode,
}

/// The `sandbox` object of config.json.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Policy {
    /// Run the model's commands in the sandbox. Off unless turned on (new installs of the app turn it on).
    pub enabled: bool,
    pub preset: Preset,
    pub filesystem: Files,
    pub network: Network,
    pub escape: Escape,
    pub if_unavailable: Unavailable,
}

impl Policy {
    /// The policy with a preset's lists filled in (a custom policy as written).
    pub fn effective(&self) -> Policy {
        let mut p = self.clone();
        match p.preset {
            Preset::ReadOnly => {
                p.filesystem = Files::read_only();
                p.network = Network { mode: NetMode::Off };
            }
            Preset::Workspace => {
                p.filesystem = Files::workspace();
                p.network = Network { mode: NetMode::All };
            }
            Preset::Custom => {}
        }
        p
    }

    /// One line for the model: what commands in this sandbox can do.
    pub fn summary(&self) -> String {
        let p = self.effective();
        let writes = match p.preset {
            Preset::ReadOnly => "only the session's temporary folder ($TMPDIR)".to_string(),
            _ => {
                let names: Vec<&str> = p
                    .filesystem
                    .write
                    .iter()
                    .map(|w| match w.as_str() {
                        "{workdir}" => "the working folder",
                        "{source_dirs}" => "the project's source folders",
                        "{session_tmp}" | "{tmp}" => "temporary folders",
                        "{memory}" => "the memory folder",
                        _ => "",
                    })
                    .filter(|s| !s.is_empty())
                    .fold(Vec::new(), |mut v, s| {
                        if !v.contains(&s) {
                            v.push(s);
                        }
                        v
                    });
                let extra = p.filesystem.write.iter().filter(|w| !w.starts_with('{')).count();
                let mut s = names.join(", ");
                if extra > 0 {
                    s.push_str(&format!(" and {extra} other folder(s) such as package caches"));
                }
                s
            }
        };
        let net = match p.network.mode {
            NetMode::Off => "the network is off",
            NetMode::All => "the network is on",
        };
        format!(
            "Commands run in a sandbox ({} preset): they can change files in {writes}; secrets such as ~/.ssh are hidden; \
             {net}. A line starting \"[sandbox]\" after a command's output says what the sandbox blocked.",
            p.preset.label()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn short_config_reads_as_the_workspace_preset() {
        let p: Policy = serde_json::from_value(json!({"enabled": true, "preset": "workspace"})).unwrap();
        assert!(p.enabled);
        assert_eq!(p.effective().filesystem, Files::workspace());
        let p: Policy = serde_json::from_value(json!({})).unwrap();
        assert!(!p.enabled);
    }

    #[test]
    fn presets_replace_the_lists_and_custom_keeps_them() {
        let mut p = Policy { preset: Preset::ReadOnly, ..Default::default() };
        p.filesystem.write = vec!["/x".into()];
        let e = p.effective();
        assert_eq!(e.filesystem.write, vec!["{session_tmp}"]);
        assert_eq!(e.network.mode, NetMode::Off);
        p.preset = Preset::Custom;
        assert_eq!(p.effective().filesystem.write, vec!["/x"]);
        let v = serde_json::to_value(Policy { preset: Preset::ReadOnly, ..Default::default() }).unwrap();
        assert_eq!(v["preset"], "read-only");
        assert_eq!(v["network"]["mode"], "all");
    }

    #[test]
    fn summary_names_what_commands_can_change() {
        let s = Policy { enabled: true, ..Default::default() }.summary();
        assert!(s.contains("the working folder, the project's source folders, temporary folders, the memory folder"), "{s}");
        assert!(s.contains("the network is on"), "{s}");
        let s = Policy { enabled: true, preset: Preset::ReadOnly, ..Default::default() }.summary();
        assert!(s.contains("only the session's temporary folder"), "{s}");
        assert!(s.contains("the network is off"), "{s}");
    }
}
