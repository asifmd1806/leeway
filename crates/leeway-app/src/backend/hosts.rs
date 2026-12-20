//! SSH hosts: which are kept connected, Settings > SSH hosts' commands, and browsing for a folder on this computer or a
//! host.

use super::*;

impl Backend {
    /// The hosts that are always connected: every host in Settings > SSH hosts, and every host a project's folder
    /// is on.
    pub(super) fn host_targets(&self) -> Vec<String> {
        let mut targets: Vec<String> =
            leeway_host::hosts::HostsFile::load().unwrap_or_default().hosts.into_iter().map(|h| h.name).collect();
        if let Ok(store) = Projects::load(&project::default_path()) {
            for p in &store.projects {
                for f in std::iter::once(&p.workdir).chain(p.sources.iter()) {
                    if let project::Folder::Ssh { host, .. } = f {
                        if !targets.iter().any(|t| crate::remote::key(t) == crate::remote::key(host)) {
                            targets.push(host.clone());
                        }
                    }
                }
            }
        }
        targets
    }

    /// The folders in one folder, on this computer or (with `host`) on an SSH host through its relay: the folder
    /// browser a project's folders are picked with. With `name`, that folder is made first and its listing returned.
    pub fn browse_folder(&self, a: Browse) -> Res<Value> {
        let host = a.host.as_deref().map(str::trim).filter(|h| !h.is_empty());
        if let Some(host) = host {
            let relay = self.hosts.relay(host).ok_or_else(|| format!("{host} isn't connected."))?;
            let args = serde_json::json!({"path": a.path, "hidden": a.hidden, "name": a.name});
            return relay.call("browse_folder", args, std::time::Duration::from_secs(20));
        }
        let path = a.path.as_deref().unwrap_or("");
        let listing = match a.name.as_deref() {
            Some(name) => crate::browse::make(path, name, a.hidden)?,
            None => crate::browse::list(path, a.hidden)?,
        };
        serde_json::to_value(listing).map_err(err)
    }

    /// Connect every host that should be connected (see [`crate::remote`]), each on its own thread. The desktop app
    /// and `leeway serve` call this once they start.
    pub fn start_hosts(&self) {
        self.hosts.start(&self.host_targets());
    }

    /// The SSH hosts and their connections (see [`crate::remote`]).
    pub fn ssh_hosts(&self) -> &crate::remote::Hosts {
        &self.hosts
    }

    /// Settings > SSH hosts: `list`; `save` (`entry`, `original` when editing, `password` to keep or `forget_password`);
    /// `remove`; and for one host (`name`): `connect` (also Install, after a failed install), `trust` (accept its key)
    /// and `stop`; `set_downloads` (`url`, or none for the GitHub release). Each answers with the list, as `list` does;
    /// connections change after, as `hosts` events.
    pub fn hosts(&self, action: &str, args: Value) -> Res<Value> {
        use leeway_host::hosts::{HostEntry, HostsFile};
        #[derive(Deserialize)]
        struct Save {
            entry: HostEntry,
            #[serde(default)]
            original: Option<String>,
            #[serde(default)]
            password: Option<String>,
            #[serde(default)]
            forget_password: bool,
        }
        #[derive(Deserialize)]
        struct Name {
            name: String,
        }
        #[derive(Deserialize)]
        struct Url {
            #[serde(default)]
            url: Option<String>,
        }
        fn arg<T: for<'de> Deserialize<'de>>(args: Value) -> Res<T> {
            serde_json::from_value(args).map_err(|e| format!("bad arguments: {e}"))
        }
        let name = |args: Value| -> Res<String> {
            let n = arg::<Name>(args)?.name;
            leeway_host::ssh::check_target(&n)?;
            Ok(n)
        };
        match action {
            "list" => {}
            "save" => {
                let a: Save = arg(args)?;
                let mut file = HostsFile::load()?;
                let kept = file.upsert(&a.entry, a.original.as_deref())?;
                let password = a.password.filter(|p| !p.is_empty());
                if password.is_some() && !crate::secrets::available() {
                    return Err("this Leeway can't keep passwords; use the desktop app, or a key".into());
                }
                file.save()?;
                if let Some(old) = a.original.as_deref().filter(|o| !o.eq_ignore_ascii_case(&kept.name)) {
                    let _ = crate::secrets::set_password(old, None);
                    self.hosts.forget(old);
                }
                if let Some(p) = password {
                    crate::secrets::set_password(&kept.name, Some(&p))?;
                } else if a.forget_password {
                    crate::secrets::set_password(&kept.name, None)?;
                } else if kept.auth != leeway_host::hosts::Auth::Password {
                    let _ = crate::secrets::set_password(&kept.name, None);
                }
                if self.hosts.started() {
                    self.hosts.connect(&kept.name);
                }
            }
            "remove" => {
                let n = name(args)?;
                let mut file = HostsFile::load()?;
                if file.remove(&n) {
                    file.save()?;
                }
                let _ = crate::secrets::set_password(&n, None);
                let used = self.host_targets().iter().any(|t| crate::remote::key(t) == crate::remote::key(&n));
                if used {
                    self.hosts.sync(&self.host_targets());
                } else {
                    self.hosts.forget(&n);
                }
            }
            "import" => {
                let n = name(args)?;
                let config = leeway_host::sshconfig::hosts(&leeway_host::sshconfig::user_config());
                let mut file = HostsFile::load()?;
                let c = file
                    .importable(&config)
                    .into_iter()
                    .find(|c| c.name.eq_ignore_ascii_case(&n))
                    .ok_or_else(|| match file.get(&n) {
                        Some(_) => format!("{n} is already added"),
                        None => format!("~/.ssh/config names no host {n}"),
                    })?
                    .clone();
                // Only the name: the rest keeps coming from ~/.ssh/config, as ssh reads it.
                file.upsert(&HostEntry { name: c.name.clone(), ..Default::default() }, None)?;
                file.save()?;
                if self.hosts.started() {
                    self.hosts.connect(&c.name);
                }
            }
            "connect" => self.hosts.connect(&name(args)?),
            "trust" => self.hosts.trust(&name(args)?),
            "stop" => self.hosts.stop(&name(args)?),
            "set_downloads" => {
                let url = arg::<Url>(args)?.url.map(|u| u.trim().to_string()).filter(|u| !u.is_empty());
                if let Some(u) = &url {
                    if !(u.starts_with("https://") || u.starts_with("http://") || u.starts_with("file://")) {
                        return Err("the download address must start with https://".into());
                    }
                    if u.chars().any(|c| c.is_whitespace() || c.is_control() || c == '\'' || c == '"') {
                        return Err("the download address can't have spaces or quotes in it".into());
                    }
                }
                let mut file = HostsFile::load()?;
                file.downloads = url;
                file.save()?;
            }
            other => return Err(format!("unknown hosts action: {other}")),
        }
        self.host_list()
    }

    pub(super) fn host_list(&self) -> Res<Value> {
        let file = leeway_host::hosts::HostsFile::load()?;
        let config = leeway_host::sshconfig::hosts(&leeway_host::sshconfig::user_config());
        let statuses = self.hosts.statuses();
        let rows: Vec<Value> = file
            .rows(&config)
            .into_iter()
            .map(|r| {
                let k = crate::remote::key(&r.name);
                let status = statuses
                    .iter()
                    .find(|s| s.name == k)
                    .cloned()
                    .unwrap_or(crate::remote::HostStatus { name: k, ..Default::default() });
                let password = r.auth == leeway_host::hosts::Auth::Password
                    && crate::secrets::password(&r.name).ok().flatten().is_some();
                let mut v = serde_json::to_value(&r).unwrap_or_default();
                v["status"] = serde_json::to_value(status).unwrap_or_default();
                v["password_saved"] = json!(password);
                v
            })
            .collect();
        // Hosts connected for a project's folder that neither list names.
        let named: Vec<String> = rows.iter().filter_map(|r| r["name"].as_str()).map(crate::remote::key).collect();
        let extra: Vec<Value> = statuses
            .iter()
            .filter(|s| !named.contains(&s.name))
            .map(|s| {
                json!({"name": s.name, "leeway": false, "ssh_config": false, "hostname": s.name, "auth": "key",
                            "entry": {"name": s.name}, "status": s, "password_saved": false})
            })
            .collect();
        let version = crate::remote::relay_version();
        Ok(json!({
            "hosts": rows.into_iter().chain(extra).collect::<Vec<_>>(),
            "importable": file.importable(&config),
            "downloads": file.downloads,
            "default_downloads": leeway_host::install::DEFAULT_DOWNLOADS,
            "version": version,
            "passwords": crate::secrets::available(),
        }))
    }
}
