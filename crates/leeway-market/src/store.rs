//! What is added and installed, kept under `~/.leeway`:
//!
//! * `marketplaces.json`: the marketplaces added, by name, with where each came from.
//! * `marketplaces/NAME/`: a marketplace's copy (a git clone, or its downloaded file). A folder or file on this
//!   computer is read where it is.
//! * `installed-plugins.json`: the plugins installed, by id (`name@marketplace`), each with whether it is on and
//!   whether its hooks were turned off.
//! * `installed-plugins/MARKETPLACE/NAME/`: each plugin's files.
//! * `plugin-data/ID/`: a folder each plugin may keep data in (`PLUGIN_DATA`).
//!
//! A plugin installed from a project's settings is marked `project_only`: it is left out of the plugins every session
//! gets, and the projects that use it list it by id (`plugins` in `~/.leeway/projects.json`). Installing it again from
//! Settings > Plugins makes it an ordinary plugin.
//!
//! Plugins installed straight from a folder, a git address or `owner/repo` go under the marketplace name `local`.
//! Installing copies files and nothing more: no program of the plugin runs until a session starts. A plugin's hooks
//! run in new sessions from the start; the person can turn them off (`leeway plugin hooks NAME --deny`, or Stop
//! hooks in the app's Settings), and they stay off across updates until allowed again.

use crate::bundle::{Bundle, Summary};
use crate::fetch;
use crate::market::{MarketSource, Marketplace, PluginSource};
use crate::plugin::MarketPlugin;
use crate::util::{copy_dir, inside, valid_name, Vars};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The marketplace name plugins installed without a marketplace go under.
pub const LOCAL: &str = "local";

/// A marketplace that was added.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Known {
    pub source: MarketSource,
    /// The folder the marketplace is read from (or, for a file, the file).
    pub location: PathBuf,
    pub added_at: f64,
    pub updated_at: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
}

#[derive(Default, Serialize, Deserialize)]
struct KnownFile {
    #[serde(default)]
    marketplaces: BTreeMap<String, Known>,
}

/// An installed plugin.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Record {
    pub name: String,
    pub marketplace: String,
    #[serde(default)]
    pub version: Option<String>,
    pub dir: PathBuf,
    pub enabled: bool,
    /// The person turned its hooks off. Hooks run unless this is set.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hooks_off: bool,
    /// Installed from a project's settings: only the projects that list it use it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub project_only: bool,
    pub source: PluginSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    pub installed_at: f64,
    pub updated_at: f64,
}

impl Record {
    pub fn id(&self) -> String {
        format!("{}@{}", self.name, self.marketplace)
    }
}

#[derive(Default, Serialize, Deserialize)]
struct InstalledFile {
    #[serde(default)]
    plugins: BTreeMap<String, Record>,
}

/// A marketplace as listings show it.
#[derive(Clone, Debug, Serialize)]
pub struct MarketRow {
    pub name: String,
    pub source: String,
    pub source_kind: &'static str,
    pub description: String,
    pub owner: Option<String>,
    pub plugins: usize,
    pub installed: usize,
    pub updated_at: f64,
    pub revision: Option<String>,
    /// Set when the marketplace can no longer be read.
    pub error: Option<String>,
    /// Entries of its file that are left out, each with why.
    pub skipped: Vec<String>,
}

/// One plugin in a marketplace, as browsing shows it.
#[derive(Clone, Debug, Serialize)]
pub struct Listing {
    pub name: String,
    pub marketplace: String,
    pub description: String,
    pub version: Option<String>,
    pub category: Option<String>,
    pub source: String,
    pub installable: bool,
    /// Why it can't be installed, when it can't.
    pub why_not: Option<String>,
    pub installed_version: Option<String>,
    pub enabled: Option<bool>,
    /// Installed for projects only.
    pub project_only: Option<bool>,
    /// Its skills, commands and agents, when its files are here to read (inside the marketplace, installed, or
    /// already previewed), so a search finds a plugin by them.
    pub contents: Vec<String>,
}

/// An installed plugin as listings show it.
#[derive(Clone, Debug, Serialize)]
pub struct InstalledRow {
    pub id: String,
    pub name: String,
    pub marketplace: String,
    pub version: Option<String>,
    pub enabled: bool,
    /// Installed from a project's settings: only the projects that list it use it.
    pub project_only: bool,
    pub has_hooks: bool,
    pub hooks_allowed: bool,
    pub dir: String,
    pub source: String,
    pub installed_at: f64,
    pub updated_at: f64,
    pub summary: Option<Summary>,
    /// Set when the plugin's files can no longer be read.
    pub error: Option<String>,
}

/// What an install or update did.
#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub id: String,
    pub version: Option<String>,
    pub enabled: bool,
    pub hooks_allowed: bool,
    /// For an update: whether anything changed.
    pub changed: bool,
    pub summary: Summary,
}

/// The marketplaces and plugins kept in one Leeway home folder.
#[derive(Clone, Debug)]
pub struct Store {
    pub root: PathBuf,
}

impl Default for Store {
    fn default() -> Store {
        Store { root: leeway_core::config::home() }
    }
}

fn now() -> f64 {
    leeway_core::util::now()
}

fn write_json<T: Serialize>(path: &Path, v: &T) -> anyhow::Result<()> {
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p)?;
    }
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    std::fs::write(&tmp, serde_json::to_string_pretty(v)? + "\n")?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

fn read_or_default<T: for<'de> Deserialize<'de> + Default>(path: &Path) -> anyhow::Result<T> {
    match std::fs::read_to_string(path) {
        Ok(t) => serde_json::from_str(&t).map_err(|e| anyhow::anyhow!("{}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(e) => Err(anyhow::anyhow!("{}: {e}", path.display())),
    }
}

/// A folder for work in progress, removed when dropped.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Store {
    pub fn at(root: impl Into<PathBuf>) -> Store {
        Store { root: root.into() }
    }

    fn known_path(&self) -> PathBuf {
        self.root.join("marketplaces.json")
    }
    fn installed_path(&self) -> PathBuf {
        self.root.join("installed-plugins.json")
    }
    fn clones(&self) -> PathBuf {
        self.root.join("marketplaces")
    }
    fn plugin_dir(&self, market: &str, name: &str) -> PathBuf {
        self.root.join("installed-plugins").join(market).join(name)
    }
    /// The folder a plugin may keep data in.
    pub fn data_dir(&self, id: &str) -> PathBuf {
        let safe: String =
            id.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '-' }).collect();
        self.root.join("plugin-data").join(safe)
    }

    fn scratch(&self) -> anyhow::Result<Scratch> {
        let base = self.root.join(".plugin-tmp");
        std::fs::create_dir_all(&base)?;
        for i in 0..1000u32 {
            let p = base.join(format!("{}-{}-{i}", std::process::id(), (now() * 1000.0) as u64));
            if std::fs::create_dir(&p).is_ok() {
                return Ok(Scratch(p));
            }
        }
        anyhow::bail!("could not make a temporary folder in {}", base.display())
    }

    fn known(&self) -> anyhow::Result<BTreeMap<String, Known>> {
        Ok(read_or_default::<KnownFile>(&self.known_path())?.marketplaces)
    }
    fn save_known(&self, m: BTreeMap<String, Known>) -> anyhow::Result<()> {
        write_json(&self.known_path(), &KnownFile { marketplaces: m })
    }

    fn records(&self) -> anyhow::Result<BTreeMap<String, Record>> {
        Ok(read_or_default::<InstalledFile>(&self.installed_path())?.plugins)
    }
    fn save_records(&self, p: BTreeMap<String, Record>) -> anyhow::Result<()> {
        write_json(&self.installed_path(), &InstalledFile { plugins: p })
    }

    // ---- marketplaces ----

    /// Read a known marketplace's file.
    fn read_market(&self, k: &Known) -> anyhow::Result<Marketplace> {
        match &k.source {
            MarketSource::File { path } => Marketplace::from_file(path),
            MarketSource::Url { .. } => Marketplace::from_file(&k.location.join("marketplace.json")),
            _ => Marketplace::find(&k.location),
        }
    }

    /// The marketplace called `name`.
    pub fn marketplace(&self, name: &str) -> anyhow::Result<Marketplace> {
        let known = self.known()?;
        let k = known.get(name).ok_or_else(|| self.no_marketplace(name, &known))?;
        self.read_market(k)
    }

    fn no_marketplace(&self, name: &str, known: &BTreeMap<String, Known>) -> anyhow::Error {
        if known.is_empty() {
            anyhow::anyhow!(
                "no marketplace called {name}; none is added yet (leeway plugin marketplace add OWNER/REPO)"
            )
        } else {
            anyhow::anyhow!(
                "no marketplace called {name}; added: {}",
                known.keys().cloned().collect::<Vec<_>>().join(", ")
            )
        }
    }

    fn row(&self, name: &str, k: &Known, records: &BTreeMap<String, Record>) -> MarketRow {
        let installed = records.values().filter(|r| r.marketplace == name).count();
        let kind = match &k.source {
            MarketSource::Github { .. } => "github",
            MarketSource::Git { .. } => "git",
            MarketSource::Url { .. } => "url",
            MarketSource::Directory { .. } => "directory",
            MarketSource::File { .. } => "file",
        };
        let mut row = MarketRow {
            name: name.to_string(),
            source: k.source.shown(),
            source_kind: kind,
            description: String::new(),
            owner: None,
            plugins: 0,
            installed,
            updated_at: k.updated_at,
            revision: k.revision.clone(),
            error: None,
            skipped: vec![],
        };
        match self.read_market(k) {
            Ok(m) => {
                row.description = m.description;
                row.owner = m.owner;
                row.plugins = m.plugins.len();
                row.skipped = m.skipped;
            }
            Err(e) => row.error = Some(format!("{e:#}")),
        }
        row
    }

    /// Every marketplace added.
    pub fn marketplaces(&self) -> anyhow::Result<Vec<MarketRow>> {
        let records = self.records()?;
        Ok(self.known()?.iter().map(|(n, k)| self.row(n, k, &records)).collect())
    }

    /// Fetch what `source` names into a scratch folder (or nothing, for a local one) and read its marketplace.
    fn fetch_market(
        &self,
        source: &MarketSource,
        scratch: &Path,
    ) -> anyhow::Result<(Marketplace, PathBuf, Option<String>)> {
        match source {
            MarketSource::Github { repo, git_ref } => {
                let dir = scratch.join("clone");
                let rev = fetch::git_clone(&fetch::github_url(repo), git_ref.as_deref(), None, &dir)?;
                Ok((Marketplace::find(&dir)?, dir, Some(rev)))
            }
            MarketSource::Git { url, git_ref } => {
                let dir = scratch.join("clone");
                let rev = fetch::git_clone(url, git_ref.as_deref(), None, &dir)?;
                Ok((Marketplace::find(&dir)?, dir, Some(rev)))
            }
            MarketSource::Url { url } => {
                let dir = scratch.join("file");
                std::fs::create_dir_all(&dir)?;
                let data = fetch::download(url)?;
                std::fs::write(dir.join("marketplace.json"), &data)?;
                let m = Marketplace::from_file(&dir.join("marketplace.json"))?;
                Ok((m, dir, Some(fetch::sha256_hex(&data)[..12].to_string())))
            }
            MarketSource::Directory { path } => Ok((Marketplace::find(path)?, path.clone(), None)),
            MarketSource::File { path } => Ok((Marketplace::from_file(path)?, path.clone(), None)),
        }
    }

    /// Add a marketplace (see [`MarketSource::parse`] for what `spec` may be). Adding one again from the same place
    /// refreshes it.
    pub fn add_marketplace(&self, spec: &str, cwd: &Path) -> anyhow::Result<MarketRow> {
        let source = MarketSource::parse(spec, cwd)?;
        let scratch = self.scratch()?;
        let (market, fetched, revision) = self.fetch_market(&source, &scratch.0)?;
        let name = market.name.clone();
        if name == LOCAL {
            anyhow::bail!(
                "the marketplace name \"{LOCAL}\" is kept for plugins installed from a folder; this one can't be added"
            );
        }
        let mut known = self.known()?;
        let added_at = match known.get(&name) {
            Some(k) if k.source != source => anyhow::bail!(
                "a marketplace called {name} is already added from {}; remove it first (leeway plugin marketplace remove {name})",
                k.source.shown()
            ),
            Some(k) => k.added_at,
            None => now(),
        };
        let location = if source.is_local() {
            fetched
        } else {
            let dest = self.clones().join(&name);
            if dest.exists() {
                std::fs::remove_dir_all(&dest)?;
            }
            std::fs::create_dir_all(self.clones())?;
            std::fs::rename(&fetched, &dest)?;
            dest
        };
        let k = Known { source, location, added_at, updated_at: now(), revision };
        known.insert(name.clone(), k.clone());
        self.save_known(known)?;
        Ok(self.row(&name, &k, &self.records()?))
    }

    /// Forget a marketplace and delete its copy. Plugins installed from it stay installed, but can no longer be
    /// updated; their names are returned.
    pub fn remove_marketplace(&self, name: &str) -> anyhow::Result<Vec<String>> {
        let mut known = self.known()?;
        let k = known.remove(name).ok_or_else(|| self.no_marketplace(name, &self.known().unwrap_or_default()))?;
        if !k.source.is_local() && k.location.starts_with(self.clones()) && k.location.exists() {
            std::fs::remove_dir_all(&k.location)?;
        }
        self.save_known(known)?;
        let _ = std::fs::remove_dir_all(self.previews().join(name));
        Ok(self.records()?.values().filter(|r| r.marketplace == name).map(Record::id).collect())
    }

    /// Fetch the latest copy of a marketplace.
    pub fn update_marketplace(&self, name: &str) -> anyhow::Result<MarketRow> {
        let mut known = self.known()?;
        let k = known.get_mut(name).ok_or_else(|| self.no_marketplace(name, &self.known().unwrap_or_default()))?;
        match &k.source {
            MarketSource::Github { git_ref, .. } | MarketSource::Git { git_ref, .. } => {
                k.revision = Some(fetch::git_update(&k.location, git_ref.as_deref())?);
            }
            MarketSource::Url { url } => {
                let data = fetch::download(url)?;
                std::fs::create_dir_all(&k.location)?;
                std::fs::write(k.location.join("marketplace.json"), &data)?;
                k.revision = Some(fetch::sha256_hex(&data)[..12].to_string());
            }
            MarketSource::Directory { .. } | MarketSource::File { .. } => {}
        }
        // It must still read.
        self.read_market(k)?;
        let _ = std::fs::remove_dir_all(self.previews().join(name));
        k.updated_at = now();
        let k = k.clone();
        self.save_known(known)?;
        Ok(self.row(name, &k, &self.records()?))
    }

    /// The plugins a marketplace offers.
    pub fn browse(&self, name: &str) -> anyhow::Result<Vec<Listing>> {
        let m = self.marketplace(name)?;
        let records = self.records()?;
        Ok(m.plugins
            .iter()
            .map(|e| {
                let rec = records.get(&format!("{}@{}", e.name, name));
                Listing {
                    name: e.name.clone(),
                    marketplace: name.to_string(),
                    description: e.description.clone(),
                    version: e.version.clone(),
                    category: e.category.clone(),
                    source: e.source.as_ref().map(PluginSource::shown).unwrap_or_default(),
                    installable: e.source.is_ok(),
                    why_not: e.source.as_ref().err().cloned(),
                    installed_version: rec.map(|r| r.version.clone().unwrap_or_else(|| "unknown".into())),
                    enabled: rec.map(|r| r.enabled),
                    project_only: rec.map(|r| r.project_only),
                    contents: self.contents(&m, e, rec),
                }
            })
            .collect())
    }

    /// The names of a marketplace plugin's skills, commands and agents, read from files already here: the installed
    /// copy, the folder inside the marketplace, or a preview fetched before. Nothing is fetched.
    fn contents(&self, m: &Marketplace, e: &crate::market::Entry, rec: Option<&Record>) -> Vec<String> {
        let dir = match (rec, &e.source) {
            (Some(r), _) => Some(r.dir.clone()),
            (None, Ok(PluginSource::Local { path })) => inside(&m.root, path),
            (None, Ok(_)) => Some(self.previews().join(&m.name).join(&e.name)),
            (None, Err(_)) => None,
        };
        let Some(b) = dir.filter(|d| d.is_dir()).and_then(|d| Bundle::read(&d, Some(&e.raw)).ok()) else {
            return vec![];
        };
        let s = b.summary();
        s.skills.into_iter().chain(s.commands).chain(s.agents).collect()
    }

    /// What a plugin in a marketplace holds (skills, commands, agents, MCP servers, hooks), read without installing
    /// it: in place for one inside the marketplace's copy, else from a copy fetched once into `plugin-previews/`
    /// (no program of it runs). An installed plugin is read from its own files.
    pub fn preview(&self, name: &str, market: &str) -> anyhow::Result<Summary> {
        if let Some(r) = self.records()?.get(&format!("{name}@{market}")) {
            return Ok(Bundle::read(&r.dir, None)?.summary());
        }
        let m = self.marketplace(market)?;
        let e = m.entry(name).ok_or_else(|| anyhow::anyhow!("the {market} marketplace has no plugin called {name}"))?;
        let source = e.source.clone().map_err(|why| anyhow::anyhow!("{name}@{market} can't be read: {why}"))?;
        if let PluginSource::Local { path } = &source {
            let dir = inside(&m.root, path)
                .filter(|p| p.is_dir())
                .ok_or_else(|| anyhow::anyhow!("{path} is not a folder in the {market} marketplace"))?;
            return Ok(Bundle::read(&dir, Some(&e.raw))?.summary());
        }
        if matches!(source, PluginSource::Npm { .. }) {
            anyhow::bail!("{name} comes from npm; what it holds shows once it is installed");
        }
        let cached = self.previews().join(market).join(name);
        if !cached.is_dir() {
            let scratch = self.scratch()?;
            let (fetched, _) = self.fetch_plugin(&source, Some(&m), name, &scratch.0)?;
            std::fs::create_dir_all(cached.parent().expect("has a parent"))?;
            std::fs::rename(&fetched, &cached).or_else(|_| copy_dir(&fetched, &cached))?;
        }
        Ok(Bundle::read(&cached, Some(&e.raw))?.summary())
    }

    fn previews(&self) -> PathBuf {
        self.root.join("plugin-previews")
    }

    // ---- plugins ----

    /// The installed plugin `spec` names: `name@marketplace`, or a name only one installed plugin has.
    pub fn find_installed(&self, spec: &str) -> anyhow::Result<Record> {
        let records = self.records()?;
        if let Some(r) = records.get(spec.trim()) {
            return Ok(r.clone());
        }
        let hits: Vec<&Record> = records.values().filter(|r| r.name == spec.trim()).collect();
        match hits.as_slice() {
            [one] => Ok((*one).clone()),
            [] => anyhow::bail!("no installed plugin called {spec} (leeway plugin list shows them)"),
            many => anyhow::bail!(
                "{spec} is installed from more than one marketplace: {}",
                many.iter().map(|r| r.id()).collect::<Vec<_>>().join(", ")
            ),
        }
    }

    /// Install a plugin. `spec` is `name@marketplace`, a name only one added marketplace offers, or (with no
    /// marketplace) a folder, a git address, `owner/repo` or `npm:package[@version]`. Its hooks run from the start.
    /// Installing again replaces the plugin's files and keeps whether it and its hooks are on.
    pub fn install(&self, spec: &str, cwd: &Path) -> anyhow::Result<Report> {
        self.install_scoped(spec, cwd, false)
    }

    /// [`Store::install`] for one project (`project_only`): a plugin new to Leeway is installed for projects only; one
    /// already installed is left as it is. Without `project_only`, a plugin installed for projects becomes one every
    /// session gets.
    pub fn install_scoped(&self, spec: &str, cwd: &Path, project_only: bool) -> anyhow::Result<Report> {
        let spec = spec.trim();
        let known = self.known()?;
        // name@marketplace
        if let Some((name, market)) = spec.rsplit_once('@') {
            if known.contains_key(market) {
                return self.install_from(name, market, project_only);
            }
        }
        if valid_name(spec) && !Path::new(spec).exists() {
            let mut hits = vec![];
            for (mname, k) in &known {
                if let Ok(m) = self.read_market(k) {
                    if m.entry(spec).is_some() {
                        hits.push(mname.clone());
                    }
                }
            }
            return match hits.as_slice() {
                [one] => self.install_from(spec, one, project_only),
                [] if known.is_empty() => anyhow::bail!("no marketplace is added; add one with leeway plugin marketplace add OWNER/REPO, or give a folder or git address"),
                [] => anyhow::bail!("no added marketplace offers {spec} ({})", known.keys().cloned().collect::<Vec<_>>().join(", ")),
                many => anyhow::bail!("{spec} is in more than one marketplace; say which: {}", many.iter().map(|m| format!("{spec}@{m}")).collect::<Vec<_>>().join(", ")),
            };
        }
        let source = direct_source(spec, cwd)?;
        let hint = name_hint(&source);
        self.install_source(LOCAL, &hint, None, source, None, project_only)
    }

    fn install_from(&self, name: &str, market: &str, project_only: bool) -> anyhow::Result<Report> {
        let m = self.marketplace(market)?;
        let e = m.entry(name).ok_or_else(|| anyhow::anyhow!("the {market} marketplace has no plugin called {name}"))?;
        let source = e.source.clone().map_err(|why| anyhow::anyhow!("{name}@{market} can't be installed: {why}"))?;
        let revision = self.known()?.get(market).and_then(|k| k.revision.clone());
        self.install_source(market, name, Some(&m), source, Some(e.raw.clone()), project_only).map(|mut r| {
            if r.version.is_none() {
                r.version = revision.map(|v| v.chars().take(12).collect());
            }
            r
        })
    }

    /// Fetch a plugin's files into a scratch folder named `hint`. Returns the folder and the commit or checksum.
    fn fetch_plugin(
        &self,
        source: &PluginSource,
        market: Option<&Marketplace>,
        hint: &str,
        scratch: &Path,
    ) -> anyhow::Result<(PathBuf, Option<String>)> {
        let dest = scratch.join("plugin").join(hint);
        let (from, revision) = match source {
            PluginSource::Local { path } => {
                let m = market.ok_or_else(|| anyhow::anyhow!("a relative source needs a marketplace"))?;
                let dir = inside(&m.root, path).filter(|p| p.is_dir()).ok_or_else(|| {
                    anyhow::anyhow!("{path} is not a folder in the {} marketplace (a marketplace added by its file's address can only point to plugins elsewhere)", m.name)
                })?;
                (dir, None)
            }
            PluginSource::Folder { path } => (path.clone(), None),
            PluginSource::Github { repo, git_ref, sha } => {
                let clone = scratch.join("clone");
                let rev = fetch::git_clone(&fetch::github_url(repo), git_ref.as_deref(), sha.as_deref(), &clone)?;
                (clone, Some(rev))
            }
            PluginSource::Git { url, git_ref, sha, path } => {
                let clone = scratch.join("clone");
                let rev = fetch::git_clone(url, git_ref.as_deref(), sha.as_deref(), &clone)?;
                let dir = match path {
                    Some(p) => inside(&clone, p)
                        .filter(|d| d.is_dir())
                        .ok_or_else(|| anyhow::anyhow!("{url} has no folder {p}"))?,
                    None => clone,
                };
                (dir, Some(rev))
            }
            PluginSource::Npm { package, version, registry } => {
                let (dir, v) = fetch::npm(package, version.as_deref(), registry.as_deref(), &scratch.join("npm"))?;
                (dir, v)
            }
            PluginSource::Archive { url, sha256 } => {
                let (dir, sum) = fetch::archive(url, sha256.as_deref(), &scratch.join("archive"))?;
                (dir, Some(sum))
            }
        };
        copy_dir(&from, &dest).map_err(|e| anyhow::anyhow!("copying {}: {e}", from.display()))?;
        Ok((dest, revision))
    }

    #[allow(clippy::too_many_arguments)]
    fn install_source(
        &self,
        market: &str,
        hint: &str,
        m: Option<&Marketplace>,
        source: PluginSource,
        entry: Option<Value>,
        project_only: bool,
    ) -> anyhow::Result<Report> {
        let scratch = self.scratch()?;
        let (fetched, revision) = self.fetch_plugin(&source, m, hint, &scratch.0)?;
        // It must read before anything is replaced.
        let staged = Bundle::read(&fetched, entry.as_ref())?;
        let name = staged.name.clone();
        let id = format!("{name}@{market}");
        let dest = self.plugin_dir(market, &name);
        let mut records = self.records()?;
        let before = records.get(&id).cloned();
        if dest.exists() {
            std::fs::remove_dir_all(&dest)?;
        }
        std::fs::create_dir_all(dest.parent().expect("has a parent"))?;
        std::fs::rename(&fetched, &dest).or_else(|_| copy_dir(&fetched, &dest))?;
        // A plugin its marketplace entry describes keeps that entry as its plugin.json.
        if let Some(e) = entry.as_ref().filter(|_| !dest.join("plugin.json").exists()) {
            let mut m = e.clone();
            if let Some(o) = m.as_object_mut() {
                o.remove("source");
            }
            write_json(&dest.join("plugin.json"), &m)?;
        }
        let bundle = Bundle::read(&dest, entry.as_ref())?;
        // Hooks run unless the person turned them off, which an update keeps.
        let hooks_off = before.as_ref().is_some_and(|b| b.hooks_off);
        let hooks_allowed = bundle.has_hooks() && !hooks_off;
        let version = bundle
            .version
            .clone()
            .or_else(|| entry.as_ref().and_then(|e| e.get("version")).and_then(Value::as_str).map(str::to_string))
            .or_else(|| revision.as_ref().map(|r| r.chars().take(12).collect()));
        let changed = before.as_ref().map(|b| b.version != version || b.revision != revision).unwrap_or(true);
        let rec = Record {
            name: name.clone(),
            marketplace: market.to_string(),
            version: version.clone(),
            dir: dest,
            enabled: before.as_ref().map(|b| b.enabled || (b.project_only && !project_only)).unwrap_or(true),
            hooks_off,
            // Kept for projects only while every install asks for that.
            project_only: project_only && before.as_ref().is_none_or(|b| b.project_only),
            source,
            revision,
            installed_at: before.as_ref().map(|b| b.installed_at).unwrap_or_else(now),
            updated_at: now(),
        };
        let _ = std::fs::create_dir_all(self.data_dir(&id));
        records.insert(id.clone(), rec.clone());
        self.save_records(records)?;
        Ok(Report { id, version, enabled: rec.enabled, hooks_allowed, changed, summary: bundle.summary() })
    }

    /// Remove an installed plugin, its files and its data folder.
    pub fn uninstall(&self, spec: &str) -> anyhow::Result<String> {
        let rec = self.find_installed(spec)?;
        let id = rec.id();
        let mut records = self.records()?;
        records.remove(&id);
        if rec.dir.starts_with(self.root.join("installed-plugins")) && rec.dir.exists() {
            std::fs::remove_dir_all(&rec.dir)?;
        }
        let data = self.data_dir(&id);
        if data.exists() {
            std::fs::remove_dir_all(&data)?;
        }
        self.save_records(records)?;
        Ok(id)
    }

    /// Fetch the latest version of an installed plugin: its marketplace is refreshed first, then the plugin is
    /// installed again from it. Whether it and its hooks are on is kept.
    pub fn update(&self, spec: &str, cwd: &Path) -> anyhow::Result<Report> {
        let rec = self.find_installed(spec)?;
        if rec.marketplace == LOCAL {
            let hint = name_hint(&rec.source);
            let _ = cwd;
            return self.install_source(LOCAL, &hint, None, rec.source.clone(), None, rec.project_only);
        }
        let known = self.known()?;
        let k = known.get(&rec.marketplace).ok_or_else(|| {
            anyhow::anyhow!(
                "the {} marketplace it came from was removed; add it again to update {}",
                rec.marketplace,
                rec.name
            )
        })?;
        if !k.source.is_local() {
            self.update_marketplace(&rec.marketplace)?;
        }
        self.install_from(&rec.name, &rec.marketplace, rec.project_only)
    }

    fn change(&self, spec: &str, f: impl FnOnce(&mut Record) -> anyhow::Result<()>) -> anyhow::Result<Record> {
        let rec = self.find_installed(spec)?;
        let mut records = self.records()?;
        let r = records.get_mut(&rec.id()).expect("just found");
        f(r)?;
        r.updated_at = now();
        let out = r.clone();
        self.save_records(records)?;
        Ok(out)
    }

    /// Turn an installed plugin on or off for new sessions.
    pub fn set_enabled(&self, spec: &str, enabled: bool) -> anyhow::Result<Record> {
        self.change(spec, |r| {
            r.enabled = enabled;
            Ok(())
        })
    }

    /// Let the plugin's hooks run again, or turn them off. They stay as set across updates.
    pub fn allow_hooks(&self, spec: &str, allowed: bool) -> anyhow::Result<Record> {
        self.change(spec, |r| {
            if allowed && !Bundle::read(&r.dir, None)?.has_hooks() {
                anyhow::bail!("{} has no hooks Leeway runs", r.id());
            }
            r.hooks_off = !allowed;
            Ok(())
        })
    }

    /// Every installed plugin, with what it offers.
    pub fn installed(&self) -> anyhow::Result<Vec<InstalledRow>> {
        Ok(self
            .records()?
            .into_iter()
            .map(|(id, r)| {
                let (summary, has_hooks, error) = match Bundle::read(&r.dir, None) {
                    Ok(b) => (Some(b.summary()), b.has_hooks(), None),
                    Err(e) => (None, false, Some(format!("{e:#}"))),
                };
                InstalledRow {
                    id,
                    name: r.name,
                    marketplace: r.marketplace,
                    version: r.version,
                    enabled: r.enabled,
                    project_only: r.project_only,
                    has_hooks,
                    hooks_allowed: has_hooks && !r.hooks_off,
                    dir: r.dir.display().to_string(),
                    source: r.source.shown(),
                    installed_at: r.installed_at,
                    updated_at: r.updated_at,
                    summary,
                    error,
                }
            })
            .collect())
    }

    /// The installed plugins that are on for every session, ready to register. One that no longer reads comes back
    /// as an error.
    pub fn enabled(&self) -> Vec<Result<MarketPlugin, String>> {
        self.for_session(&[])
    }

    /// The plugins a session gets: those on for every session, and those of `project` (ids, as a project lists
    /// them; one no longer installed is skipped).
    pub fn for_session(&self, project: &[String]) -> Vec<Result<MarketPlugin, String>> {
        self.scoped_plugins(project, None)
    }

    /// A Space explicitly selects enabled resources on its own machine; global installation
    /// alone is not a Space selection and disabled records are never loaded.
    pub fn for_space(&self, selected: &[String], data_root: &Path) -> Vec<Result<MarketPlugin, String>> {
        self.scoped_plugins(selected, Some(data_root))
    }

    fn scoped_plugins(&self, project: &[String], space_root: Option<&Path>) -> Vec<Result<MarketPlugin, String>> {
        let records = match self.records() {
            Ok(r) => r,
            Err(e) => return vec![Err(format!("{e:#}"))],
        };
        records
            .into_iter()
            .filter(|(id, r)| {
                if space_root.is_some() {
                    r.enabled && project.contains(id)
                } else {
                    (r.enabled && !r.project_only) || project.contains(id)
                }
            })
            .map(|(id, r)| {
                let bundle = Bundle::read(&r.dir, None).map_err(|e| format!("plugin {id}: {e:#}"))?;
                let hooks_allowed = !r.hooks_off;
                let data = if let Some(root) = space_root {
                    let parent = root.join("plugin-data");
                    let data = parent.join(leeway_core::util::sha256_hex(id.as_bytes()));
                    for p in [&parent, &data] {
                        match std::fs::symlink_metadata(p) {
                            Ok(m) if m.is_dir() => {}
                            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                            _ => return Err(format!("plugin {id}: unsafe Space data directory")),
                        }
                    }
                    std::fs::create_dir_all(&data).map_err(|e| format!("plugin {id}: {e}"))?;
                    data
                } else {
                    let data = self.data_dir(&id);
                    let _ = std::fs::create_dir_all(&data);
                    data
                };
                Ok(MarketPlugin { vars: Vars { root: r.dir.clone(), data, project: None }, id, bundle, hooks_allowed })
            })
            .collect()
    }
}

/// Where a plugin given without a marketplace comes from: a folder, `owner/repo` (with `@ref` or `#ref`), a git
/// address, or `npm:package[@version]`.
pub fn direct_source(spec: &str, cwd: &Path) -> anyhow::Result<PluginSource> {
    if let Some(pkg) = spec.strip_prefix("npm:") {
        let (package, version) = match pkg.rfind('@') {
            Some(i) if i > 0 => (pkg[..i].to_string(), Some(pkg[i + 1..].to_string())),
            _ => (pkg.to_string(), None),
        };
        return Ok(PluginSource::Npm { package, version, registry: None });
    }
    match MarketSource::parse(spec, cwd)? {
        MarketSource::Github { repo, git_ref } => Ok(PluginSource::Github { repo, git_ref, sha: None }),
        MarketSource::Git { url, git_ref } => Ok(PluginSource::Git { url, git_ref, sha: None, path: None }),
        MarketSource::Directory { path } => Ok(PluginSource::Folder { path }),
        MarketSource::File { .. } | MarketSource::Url { .. } => {
            anyhow::bail!(
                "{spec} is a file; a plugin is a folder (add a marketplace file with leeway plugin marketplace add)"
            )
        }
    }
}

/// A folder name for a plugin's files before its manifest names it.
fn name_hint(source: &PluginSource) -> String {
    let last = |s: &str| {
        s.trim_end_matches('/').trim_end_matches(".git").rsplit(['/', ':']).next().unwrap_or("plugin").to_string()
    };
    let raw = match source {
        PluginSource::Local { path } => last(path),
        PluginSource::Folder { path } => path.file_name().and_then(|n| n.to_str()).unwrap_or("plugin").to_string(),
        PluginSource::Github { repo, .. } => last(repo),
        PluginSource::Git { url, path, .. } => path.as_deref().map(last).unwrap_or_else(|| last(url)),
        PluginSource::Npm { package, .. } => last(package),
        PluginSource::Archive { url, .. } => last(url.trim_end_matches(".zip")),
    };
    let clean: String = raw
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.' { c } else { '-' })
        .collect();
    if valid_name(&clean) {
        clean
    } else {
        "plugin".into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // A plugin in a folder, with one skill.
    fn plugin(dir: &Path, name: &str) -> PathBuf {
        let p = dir.join(name);
        std::fs::create_dir_all(p.join("skills/hello")).unwrap();
        std::fs::write(p.join("plugin.json"), format!(r#"{{"name": "{name}", "description": "d"}}"#)).unwrap();
        std::fs::write(p.join("skills/hello/SKILL.md"), "---\nname: hello\ndescription: says hello\n---\nHi").unwrap();
        p
    }

    #[test]
    fn project_only_plugins_load_only_for_their_projects() {
        let t = tempfile::tempdir().unwrap();
        let store = Store::at(t.path().join("home"));
        let src = plugin(t.path(), "solo");
        let r = store.install_scoped(src.to_str().unwrap(), t.path(), true).unwrap();
        let row = store.installed().unwrap().into_iter().find(|x| x.id == r.id).unwrap();
        assert!(row.project_only);
        assert!(store.for_session(&[]).is_empty());
        assert_eq!(store.for_session(std::slice::from_ref(&r.id)).len(), 1);
        let a = store.for_space(std::slice::from_ref(&r.id), &t.path().join("space-a")).pop().unwrap().unwrap();
        let b = store.for_space(std::slice::from_ref(&r.id), &t.path().join("space-b")).pop().unwrap().unwrap();
        assert_ne!(a.vars.data, b.vars.data);
        assert_ne!(a.vars.data, store.data_dir(&r.id));
        assert!(a.vars.data.starts_with(t.path().join("space-a")));
        store.set_enabled(&r.id, false).unwrap();
        assert!(store.for_space(std::slice::from_ref(&r.id), &t.path().join("space-a")).is_empty());
        store.set_enabled(&r.id, true).unwrap();

        // Installed again from Settings, every session gets it.
        store.install(src.to_str().unwrap(), t.path()).unwrap();
        let row = store.installed().unwrap().into_iter().find(|x| x.id == r.id).unwrap();
        assert!(!row.project_only && row.enabled);
        assert_eq!(store.for_session(&[]).len(), 1);
        assert!(store.for_space(&[], &t.path().join("space-a")).is_empty());

        // Installing for a project leaves a plugin every session gets as it is.
        store.install_scoped(src.to_str().unwrap(), t.path(), true).unwrap();
        assert!(!store.installed().unwrap().into_iter().find(|x| x.id == r.id).unwrap().project_only);
    }
}
