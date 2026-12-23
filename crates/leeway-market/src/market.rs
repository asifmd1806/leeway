//! Marketplaces: a list of plugins and where to get each one, in a `marketplace.json` at the root of a folder or
//! repository (or a file given by itself):
//!
//! ```json
//! {
//!   "name": "team-tools",
//!   "owner": {"name": "Platform team"},
//!   "metadata": {"pluginRoot": "./plugins"},
//!   "plugins": [
//!     {"name": "formatter", "source": "./plugins/formatter", "description": "Format on save"},
//!     {"name": "deploy", "source": {"source": "github", "repo": "acme/deploy-plugin", "ref": "v2"}},
//!     {"name": "lint", "source": {"source": "git-subdir", "url": "https://git.example.com/mono.git", "path": "tools/lint"}},
//!     {"name": "search", "source": {"source": "npm", "package": "@acme/search-plugin", "version": "1.2.0"}}
//!   ]
//! }
//! ```
//!
//! A plugin's `source` is a path inside the marketplace (`./x`, or a bare name under `metadata.pluginRoot`), or one
//! of `github` (`repo`, `ref`, `sha`), `url` (a git address; `ref`, `sha`, `path`), `git-subdir` (`url`, `path`,
//! `ref`, `sha`), `npm` (`package`, `version`, `registry`; fetched with `npm pack --ignore-scripts`, so no package
//! script runs) and `archive` (an https zip, `url` and `sha256`).

use crate::util::{inside, read_json, valid_name};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};

/// Where a marketplace comes from, as the person gave it to `leeway plugin marketplace add`.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum MarketSource {
    /// `owner/repo` on GitHub.
    Github {
        repo: String,
        #[serde(rename = "ref", default, skip_serializing_if = "Option::is_none")]
        git_ref: Option<String>,
    },
    /// Any git address.
    Git {
        url: String,
        #[serde(rename = "ref", default, skip_serializing_if = "Option::is_none")]
        git_ref: Option<String>,
    },
    /// A web address of the marketplace file itself.
    Url { url: String },
    /// A folder on this computer, read where it is.
    Directory { path: PathBuf },
    /// A marketplace file on this computer, read where it is.
    File { path: PathBuf },
}

fn split_ref(s: &str) -> (String, Option<String>) {
    match s.rsplit_once('#') {
        Some((a, r)) if !r.is_empty() => (a.to_string(), Some(r.to_string())),
        _ => (s.to_string(), None),
    }
}

fn github_repo(s: &str) -> bool {
    let mut parts = s.split('/');
    let ok = |p: Option<&str>| {
        p.is_some_and(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)))
    };
    ok(parts.next()) && ok(parts.next()) && parts.next().is_none() && !s.starts_with('.')
}

impl MarketSource {
    /// Read what the person typed: `owner/repo` (with `@ref` or `#ref`), a git address (with `#ref`), an https
    /// address of a `marketplace.json`, or a folder or `.json` file on this computer (relative to `cwd`).
    pub fn parse(spec: &str, cwd: &Path) -> anyhow::Result<MarketSource> {
        let s = spec.trim();
        if s.is_empty() {
            anyhow::bail!("give a marketplace: owner/repo, a git address, a marketplace.json address, or a folder");
        }
        if s.starts_with("https://") || s.starts_with("http://") {
            let (url, git_ref) = split_ref(s);
            let path = url.split(['?', '#']).next().unwrap_or("");
            if path.ends_with(".json") {
                if !s.starts_with("https://") {
                    anyhow::bail!("a marketplace file must come over https");
                }
                return Ok(MarketSource::Url { url: s.to_string() });
            }
            return Ok(MarketSource::Git { url, git_ref });
        }
        if s.starts_with("git@")
            || s.starts_with("ssh://")
            || s.starts_with("git://")
            || s.split('#').next().unwrap_or("").ends_with(".git") && !Path::new(s).exists()
        {
            let (url, git_ref) = split_ref(s);
            return Ok(MarketSource::Git { url, git_ref });
        }
        let expanded = match s.strip_prefix("~/") {
            Some(rest) => std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default().join(rest),
            None => PathBuf::from(s),
        };
        let local = if expanded.is_absolute() { expanded } else { cwd.join(expanded) };
        let looks_local =
            s.starts_with('.') || s.starts_with('/') || s.starts_with('~') || s.contains('\\') || local.exists();
        if looks_local {
            let p = local.canonicalize().map_err(|e| anyhow::anyhow!("{s}: {e}"))?;
            return Ok(if p.is_dir() { MarketSource::Directory { path: p } } else { MarketSource::File { path: p } });
        }
        let (repo, git_ref) = match s.split_once('@').or_else(|| s.split_once('#')) {
            Some((r, g)) if !g.is_empty() => (r.to_string(), Some(g.to_string())),
            _ => (s.to_string(), None),
        };
        if github_repo(&repo) {
            return Ok(MarketSource::Github { repo, git_ref });
        }
        anyhow::bail!(
            "{s} is not owner/repo, a git address, an https address of a marketplace.json, or a folder that exists"
        )
    }

    /// How it reads in a listing.
    pub fn shown(&self) -> String {
        let r = |g: &Option<String>| g.as_ref().map(|g| format!("#{g}")).unwrap_or_default();
        match self {
            MarketSource::Github { repo, git_ref } => format!("github:{repo}{}", r(git_ref)),
            MarketSource::Git { url, git_ref } => format!("{url}{}", r(git_ref)),
            MarketSource::Url { url } => url.clone(),
            MarketSource::Directory { path } | MarketSource::File { path } => path.display().to_string(),
        }
    }

    /// Whether the marketplace is read in place (nothing is copied, and updating has nothing to fetch).
    pub fn is_local(&self) -> bool {
        matches!(self, MarketSource::Directory { .. } | MarketSource::File { .. })
    }
}

/// Where a plugin comes from.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum PluginSource {
    /// A folder inside the marketplace (relative to its root).
    Local { path: String },
    Github {
        repo: String,
        #[serde(rename = "ref", default, skip_serializing_if = "Option::is_none")]
        git_ref: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sha: Option<String>,
    },
    /// A git address, optionally a folder inside it.
    Git {
        url: String,
        #[serde(rename = "ref", default, skip_serializing_if = "Option::is_none")]
        git_ref: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sha: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<String>,
    },
    Npm {
        package: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        version: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        registry: Option<String>,
    },
    Archive {
        url: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sha256: Option<String>,
    },
    /// A folder on this computer (for plugins installed without a marketplace).
    Folder { path: PathBuf },
}

impl PluginSource {
    pub fn kind(&self) -> &'static str {
        match self {
            PluginSource::Local { .. } => "local",
            PluginSource::Github { .. } => "github",
            PluginSource::Git { .. } => "git",
            PluginSource::Npm { .. } => "npm",
            PluginSource::Archive { .. } => "archive",
            PluginSource::Folder { .. } => "folder",
        }
    }

    /// Read an entry's `source`. `plugin_root` is the marketplace's `metadata.pluginRoot`, for bare names.
    pub fn parse(v: &Value, plugin_root: Option<&str>) -> Result<PluginSource, String> {
        let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
        match v {
            Value::String(p) => {
                let p = p.trim();
                if p.starts_with("./") || p == "." || p.starts_with("../") {
                    return Ok(PluginSource::Local { path: p.to_string() });
                }
                if p.contains("://") || p.starts_with("git@") {
                    return Ok(PluginSource::Git { url: p.to_string(), git_ref: None, sha: None, path: None });
                }
                let root = plugin_root.unwrap_or(".").trim_end_matches('/');
                Ok(PluginSource::Local { path: format!("{root}/{p}") })
            }
            Value::Object(_) => match s("source").as_deref() {
                Some("github") => {
                    let repo = s("repo").ok_or("a github source needs \"repo\"")?;
                    Ok(PluginSource::Github { repo, git_ref: s("ref"), sha: s("sha") })
                }
                Some("url") | Some("git") => {
                    let url = s("url").ok_or("a url source needs \"url\"")?;
                    Ok(PluginSource::Git { url, git_ref: s("ref"), sha: s("sha"), path: s("path") })
                }
                Some("git-subdir") => {
                    let url = s("url").or_else(|| s("repo")).ok_or("a git-subdir source needs \"url\"")?;
                    let path = s("path").ok_or("a git-subdir source needs \"path\"")?;
                    if github_repo(&url) {
                        return Ok(PluginSource::Git {
                            url: format!("https://github.com/{url}.git"),
                            git_ref: s("ref"),
                            sha: s("sha"),
                            path: Some(path),
                        });
                    }
                    Ok(PluginSource::Git { url, git_ref: s("ref"), sha: s("sha"), path: Some(path) })
                }
                Some("npm") => {
                    let package = s("package").ok_or("an npm source needs \"package\"")?;
                    Ok(PluginSource::Npm { package, version: s("version"), registry: s("registry") })
                }
                Some("archive") => {
                    let url = s("url").ok_or("an archive source needs \"url\"")?;
                    if !url.starts_with("https://") {
                        return Err("an archive must come over https".into());
                    }
                    Ok(PluginSource::Archive { url, sha256: s("sha256") })
                }
                Some(other) => Err(format!("source kind {other:?} is not supported")),
                None => Err("the source has no \"source\" kind".into()),
            },
            _ => Err("the plugin has no source".into()),
        }
    }

    pub fn shown(&self) -> String {
        match self {
            PluginSource::Local { path } => path.clone(),
            PluginSource::Github { repo, git_ref, sha } => {
                format!(
                    "github:{repo}{}",
                    sha.as_ref().or(git_ref.as_ref()).map(|r| format!("#{r}")).unwrap_or_default()
                )
            }
            PluginSource::Git { url, git_ref, sha, path } => format!(
                "{url}{}{}",
                path.as_ref().map(|p| format!(" ({p})")).unwrap_or_default(),
                sha.as_ref().or(git_ref.as_ref()).map(|r| format!(" #{r}")).unwrap_or_default()
            ),
            PluginSource::Npm { package, version, .. } => {
                format!("npm:{package}{}", version.as_ref().map(|v| format!("@{v}")).unwrap_or_default())
            }
            PluginSource::Archive { url, .. } => url.clone(),
            PluginSource::Folder { path } => path.display().to_string(),
        }
    }
}

/// One plugin in a marketplace.
#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub description: String,
    pub version: Option<String>,
    pub category: Option<String>,
    /// Where to get it, or why it can't be installed.
    pub source: Result<PluginSource, String>,
    /// The whole entry, which describes the plugin when its folder has no manifest.
    pub raw: Value,
}

/// A marketplace file, read.
#[derive(Clone, Debug)]
pub struct Marketplace {
    pub name: String,
    pub description: String,
    pub owner: Option<String>,
    /// The folder relative plugin paths are read from.
    pub root: PathBuf,
    pub file: PathBuf,
    pub plugins: Vec<Entry>,
    /// Entries left out of `plugins`, each with why: one with no name, or a name listed again.
    pub skipped: Vec<String>,
}

/// The marketplace file at the root of a folder.
pub const MARKET_FILE: &str = "marketplace.json";

impl Marketplace {
    /// The marketplace in a folder.
    pub fn find(dir: &Path) -> anyhow::Result<Marketplace> {
        let f = dir.join(MARKET_FILE);
        if !f.is_file() {
            anyhow::bail!("{} has no {MARKET_FILE}", dir.display());
        }
        Marketplace::read(&f, dir)
    }

    /// A marketplace file given by itself: its plugins' relative paths are read from the file's own folder.
    pub fn from_file(file: &Path) -> anyhow::Result<Marketplace> {
        Marketplace::read(file, file.parent().unwrap_or(Path::new(".")))
    }

    pub fn read(file: &Path, root: &Path) -> anyhow::Result<Marketplace> {
        let v = read_json(file)?;
        let name = v.get("name").and_then(Value::as_str).unwrap_or("").trim().to_string();
        if !valid_name(&name) {
            anyhow::bail!("{}: the marketplace name {name:?} must be letters, digits, ., _ or -", file.display());
        }
        let description = v
            .get("description")
            .or_else(|| v.pointer("/metadata/description"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let owner = v.pointer("/owner/name").and_then(Value::as_str).map(str::to_string);
        let plugin_root = v.pointer("/metadata/pluginRoot").or_else(|| v.get("pluginRoot")).and_then(Value::as_str);
        let mut plugins = vec![];
        let mut skipped = vec![];
        let mut seen = std::collections::BTreeSet::new();
        for (i, p) in v.get("plugins").and_then(Value::as_array).into_iter().flatten().enumerate() {
            let Some(pname) = p.get("name").and_then(Value::as_str).map(str::trim).filter(|n| !n.is_empty()) else {
                skipped.push(format!("plugin {} has no name", i + 1));
                continue;
            };
            if !seen.insert(pname.to_string()) {
                skipped.push(format!("{pname} is listed more than once; the first is kept"));
                continue;
            }
            let mut source = if valid_name(pname) {
                PluginSource::parse(p.get("source").unwrap_or(&Value::Null), plugin_root)
            } else {
                Err(format!("the name {pname:?} must be letters, digits, ., _ or -"))
            };
            if let Ok(PluginSource::Local { path }) = &source {
                if inside(root, path).is_none() {
                    source = Err(format!("{path} is outside the marketplace"));
                }
            }
            let text = |k: &str| p.get(k).and_then(Value::as_str).map(str::to_string);
            plugins.push(Entry {
                name: pname.to_string(),
                description: text("description").unwrap_or_default(),
                version: text("version"),
                category: text("category"),
                source,
                raw: p.clone(),
            });
        }
        Ok(Marketplace {
            name,
            description,
            owner,
            root: root.to_path_buf(),
            file: file.to_path_buf(),
            plugins,
            skipped,
        })
    }

    pub fn entry(&self, name: &str) -> Option<&Entry> {
        self.plugins.iter().find(|e| e.name == name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_what_people_type() {
        let cwd = tempfile::tempdir().unwrap();
        let p = |s: &str| MarketSource::parse(s, cwd.path()).unwrap();
        assert_eq!(p("acme/tools"), MarketSource::Github { repo: "acme/tools".into(), git_ref: None });
        assert_eq!(p("acme/tools@v2"), MarketSource::Github { repo: "acme/tools".into(), git_ref: Some("v2".into()) });
        assert_eq!(
            p("acme/tools#main"),
            MarketSource::Github { repo: "acme/tools".into(), git_ref: Some("main".into()) }
        );
        assert_eq!(
            p("https://github.com/acme/tools"),
            MarketSource::Git { url: "https://github.com/acme/tools".into(), git_ref: None }
        );
        assert_eq!(
            p("git@github.com:acme/tools.git#dev"),
            MarketSource::Git { url: "git@github.com:acme/tools.git".into(), git_ref: Some("dev".into()) }
        );
        assert_eq!(
            p("https://example.com/m/marketplace.json"),
            MarketSource::Url { url: "https://example.com/m/marketplace.json".into() }
        );
        std::fs::create_dir_all(cwd.path().join("mk")).unwrap();
        assert!(matches!(p("./mk"), MarketSource::Directory { .. }));
        assert!(MarketSource::parse("not a thing", cwd.path()).is_err());
        assert!(MarketSource::parse("http://example.com/marketplace.json", cwd.path()).is_err());
    }

    #[test]
    fn reads_sources_of_every_kind() {
        let root = Some("./plugins");
        let p = |v: Value| PluginSource::parse(&v, root);
        assert_eq!(p(json!("./x")), Ok(PluginSource::Local { path: "./x".into() }));
        assert_eq!(p(json!("fmt")), Ok(PluginSource::Local { path: "./plugins/fmt".into() }));
        assert_eq!(
            p(json!({"source": "github", "repo": "a/b", "ref": "v1"})),
            Ok(PluginSource::Github { repo: "a/b".into(), git_ref: Some("v1".into()), sha: None })
        );
        assert!(matches!(
            p(json!({"source": "url", "url": "https://g/x.git", "path": "p"})),
            Ok(PluginSource::Git { path: Some(_), .. })
        ));
        assert!(matches!(
            p(json!({"source": "git-subdir", "url": "https://g/x.git", "path": "p"})),
            Ok(PluginSource::Git { path: Some(_), .. })
        ));
        assert!(matches!(p(json!({"source": "npm", "package": "@a/b"})), Ok(PluginSource::Npm { .. })));
        assert!(p(json!({"source": "command", "command": "x"})).is_err());
        assert!(p(json!({"source": "archive", "url": "http://x/a.zip"})).is_err());
    }

    #[test]
    fn reads_a_marketplace_file() {
        let t = tempfile::tempdir().unwrap();
        std::fs::write(
            t.path().join("marketplace.json"),
            json!({"name": "team", "metadata": {"description": "Team tools"}, "plugins": [
                {"name": "a", "source": "./plugins/a"},
                {"name": "c", "source": "../escape"},
                {"name": "My Plugin", "source": "./plugins/m"},
                {"name": "a", "source": "./plugins/a2"},
                {"source": "./plugins/x"}
            ]})
            .to_string(),
        )
        .unwrap();
        let m = Marketplace::find(t.path()).unwrap();
        assert_eq!((m.name.as_str(), m.description.as_str()), ("team", "Team tools"));
        assert!(m.entry("a").unwrap().source.is_ok());
        assert!(m.entry("c").unwrap().source.is_err());
        assert!(m.entry("My Plugin").unwrap().source.as_ref().unwrap_err().contains("must be letters"));
        assert_eq!(m.skipped, ["a is listed more than once; the first is kept", "plugin 5 has no name"]);
        let from_file = Marketplace::from_file(&t.path().join("marketplace.json")).unwrap();
        assert_eq!(from_file.root, t.path());
        std::fs::create_dir_all(t.path().join("other")).unwrap();
        assert!(Marketplace::find(&t.path().join("other")).is_err());
    }
}
