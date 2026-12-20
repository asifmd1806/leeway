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

/// Whether commands reach the network.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NetMode {
    /// No network, except Leeway's own MCP code-mode endpoint on this computer.
    Off,
    /// Only the sites in [`Network::allow`], over HTTP and HTTPS through Leeway's proxy (see [`crate::net`]).
    Allowlist,
    /// Any site.
    #[default]
    All,
}

/// The sites an allowlist starts with: code hosting and the main package registries.
pub const DEFAULT_SITES: &[&str] = &[
    "github.com",
    "*.github.com",
    "*.githubusercontent.com",
    "registry.npmjs.org",
    "pypi.org",
    "files.pythonhosted.org",
    "crates.io",
    "index.crates.io",
    "static.crates.io",
    "proxy.golang.org",
];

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
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Network {
    pub mode: NetMode,
    /// With `allowlist`: the sites commands may reach. `example.com` is that host only; `*.example.com` is any
    /// host under it (not `example.com` itself); `10.20.0.0/24` is the IPv4 addresses in that range. An entry
    /// written with a leading `!` keeps what it covers out, whatever the other entries say.
    pub allow: Vec<String>,
}

impl Default for Network {
    fn default() -> Network {
        Network { mode: NetMode::default(), allow: strings(DEFAULT_SITES) }
    }
}

impl Network {
    fn mode(mode: NetMode) -> Network {
        Network { mode, ..Default::default() }
    }
}

/// The `sandbox` object of config.json.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Policy {
    /// Run the model's commands in the sandbox. Off unless turned on in Settings > Sandbox.
    pub enabled: bool,
    pub preset: Preset,
    pub filesystem: Files,
    pub network: Network,
    pub escape: Escape,
    pub if_unavailable: Unavailable,
    /// Set by `effective`: the preset's lists are already filled in, and anything changed since (a project's own
    /// network, say) stays.
    #[serde(skip)]
    pub filled: bool,
}

impl Policy {
    /// The policy with a preset's lists filled in (a custom policy as written). Filling an already filled policy
    /// changes nothing.
    pub fn effective(&self) -> Policy {
        let mut p = self.clone();
        if p.filled {
            return p;
        }
        p.filled = true;
        match p.preset {
            Preset::ReadOnly => {
                p.filesystem = Files::read_only();
                p.network = Network::mode(NetMode::Off);
            }
            Preset::Workspace => {
                p.filesystem = Files::workspace();
                p.network = Network::mode(NetMode::All);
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
            NetMode::Off => "the network is off".to_string(),
            NetMode::All => "the network is on".to_string(),
            NetMode::Allowlist => {
                let all: Vec<&str> = p.network.allow.iter().map(|s| s.trim()).filter(|s| !s.is_empty()).collect();
                let sites: Vec<&str> = all.iter().copied().filter(|s| !s.starts_with('!')).collect();
                let never: Vec<&str> = all.iter().filter_map(|s| s.strip_prefix('!')).map(str::trim).collect();
                let mut list = sites.iter().take(12).copied().collect::<Vec<_>>().join(", ");
                if sites.len() > 12 {
                    list.push_str(&format!(" and {} more", sites.len() - 12));
                }
                if list.is_empty() {
                    list = "none".into();
                }
                let mut never_list = never.iter().take(12).copied().collect::<Vec<_>>().join(", ");
                if never.len() > 12 {
                    never_list.push_str(&format!(" and {} more", never.len() - 12));
                }
                let never_part = if never.is_empty() { String::new() } else { format!(" (never: {never_list})") };
                format!(
                    "commands reach only these sites, over HTTP and HTTPS through the proxy set in HTTPS_PROXY: \
                     {list}{never_part}; other sites, and ssh or other protocols, are blocked"
                )
            }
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
        assert!(
            s.contains("the working folder, the project's source folders, temporary folders, the memory folder"),
            "{s}"
        );
        assert!(s.contains("the network is on"), "{s}");
        let s = Policy { enabled: true, preset: Preset::ReadOnly, ..Default::default() }.summary();
        assert!(s.contains("only the session's temporary folder"), "{s}");
        assert!(s.contains("the network is off"), "{s}");
        let mut p = Policy { enabled: true, preset: Preset::Custom, ..Default::default() };
        p.network = Network { mode: NetMode::Allowlist, allow: vec!["example.com".into(), "*.example.org".into()] };
        let s = p.summary();
        assert!(s.contains("only these sites") && s.contains("example.com, *.example.org"), "{s}");
        p.network.allow.push("!pay.example.com".into());
        let s = p.summary();
        assert!(s.contains("example.com, *.example.org (never: pay.example.com)"), "{s}");
        // A filled-in policy whose network was changed afterwards keeps the change.
        let mut p = Policy { enabled: true, ..Default::default() }.effective();
        p.network = Network { mode: NetMode::Allowlist, allow: vec!["example.com".into()] };
        assert!(p.summary().contains("only these sites"), "{}", p.summary());
        assert_eq!(p.effective().network, p.network);
    }

    #[test]
    fn an_allowlist_without_sites_starts_with_the_registries() {
        let p: Policy = serde_json::from_value(json!({"preset": "custom", "network": {"mode": "allowlist"}})).unwrap();
        assert_eq!(p.network.mode, NetMode::Allowlist);
        assert!(p.network.allow.iter().any(|s| s == "registry.npmjs.org"));
        let p: Policy =
            serde_json::from_value(json!({"preset": "custom", "network": {"mode": "allowlist", "allow": []}})).unwrap();
        assert!(p.network.allow.is_empty());
    }
}
