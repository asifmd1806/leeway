//! Getting marketplaces and plugins onto this computer: git (with the `git` program and the person's own git
//! sign-in), npm packages (`npm pack --ignore-scripts`, so no package script runs), zip archives over https, and
//! web addresses of marketplace files. Nothing fetched is run.

use crate::util::run;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const GIT_LIMIT: Duration = Duration::from_secs(300);
/// The largest file fetched over https.
const MAX_DOWNLOAD: u64 = 200 * 1024 * 1024;

fn git() -> Command {
    let mut c = Command::new("git");
    // Never wait on a password prompt, and leave large files alone.
    c.env("GIT_TERMINAL_PROMPT", "0").env("GIT_LFS_SKIP_SMUDGE", "1");
    c
}

fn git_run(c: Command, what: &str) -> anyhow::Result<String> {
    let (code, out, err) = run(c, GIT_LIMIT).map_err(|e| {
        if e.downcast_ref::<std::io::Error>().is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
            anyhow::anyhow!("{what}: git is not installed (Leeway uses it to fetch plugins)")
        } else {
            anyhow::anyhow!("{what}: {e}")
        }
    })?;
    if code != 0 {
        let msg = err.trim().lines().rfind(|l| !l.trim().is_empty()).unwrap_or("").to_string();
        anyhow::bail!("{what} failed: {}", if msg.is_empty() { format!("git exit {code}") } else { msg });
    }
    Ok(out.trim().to_string())
}

/// The address to clone for a GitHub `owner/repo`.
pub fn github_url(repo: &str) -> String {
    format!("https://github.com/{}.git", repo.trim_end_matches(".git"))
}

/// Clone `url` into `dest` (which must not exist): the tip of `git_ref` (or the default branch), or exactly `sha`.
/// Returns the commit checked out.
pub fn git_clone(url: &str, git_ref: Option<&str>, sha: Option<&str>, dest: &Path) -> anyhow::Result<String> {
    let what = format!("fetching {url}");
    if let Some(sha) = sha {
        std::fs::create_dir_all(dest)?;
        let mut c = git();
        c.arg("init").arg("-q").arg(dest);
        git_run(c, &what)?;
        let mut c = git();
        c.arg("-C").arg(dest).args(["remote", "add", "origin", url]);
        git_run(c, &what)?;
        let mut c = git();
        c.arg("-C").arg(dest).args(["fetch", "-q", "--depth", "1", "origin", sha]);
        git_run(c, &what)?;
        let mut c = git();
        c.arg("-C").arg(dest).args(["checkout", "-q", "--detach", "FETCH_HEAD"]);
        git_run(c, &what)?;
    } else {
        let mut c = git();
        c.args(["clone", "-q", "--depth", "1", "--no-tags"]);
        if let Some(r) = git_ref {
            c.arg("--branch").arg(r);
        }
        c.arg("--").arg(url).arg(dest);
        git_run(c, &what)?;
    }
    revision(dest)
}

/// The commit a clone is at.
pub fn revision(dir: &Path) -> anyhow::Result<String> {
    let mut c = git();
    c.arg("-C").arg(dir).args(["rev-parse", "HEAD"]);
    git_run(c, "reading the commit")
}

/// Bring a clone up to the tip of `git_ref` (or of the branch it was cloned from). Returns the new commit.
pub fn git_update(dir: &Path, git_ref: Option<&str>) -> anyhow::Result<String> {
    let what = format!("updating {}", dir.display());
    let mut c = git();
    c.arg("-C").arg(dir).args(["fetch", "-q", "--depth", "1", "origin", git_ref.unwrap_or("HEAD")]);
    git_run(c, &what)?;
    let mut c = git();
    c.arg("-C").arg(dir).args(["reset", "-q", "--hard", "FETCH_HEAD"]);
    git_run(c, &what)?;
    revision(dir)
}

/// Download `url` (https only) into memory.
pub fn download(url: &str) -> anyhow::Result<Vec<u8>> {
    if !url.starts_with("https://") {
        anyhow::bail!("{url}: only https addresses are fetched");
    }
    let agent = leeway_providers::http::agent_for(url, Some(300), Some(60));
    let resp = agent.get(url).set("User-Agent", "leeway").call().map_err(|e| match e {
        ureq::Error::Status(code, _) => anyhow::anyhow!("{url}: HTTP {code}"),
        other => anyhow::anyhow!("{url}: {other}"),
    })?;
    let mut buf = vec![];
    use std::io::Read;
    resp.into_reader().take(MAX_DOWNLOAD + 1).read_to_end(&mut buf)?;
    if buf.len() as u64 > MAX_DOWNLOAD {
        anyhow::bail!("{url}: larger than {} MB", MAX_DOWNLOAD / 1024 / 1024);
    }
    Ok(buf)
}

pub fn sha256_hex(data: &[u8]) -> String {
    ring::digest::digest(&ring::digest::SHA256, data).as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

/// Fetch a zip archive into `dest` and unpack it. When `sha256` is given the archive must match it. Returns the
/// plugin folder: the single top folder, when the archive has one.
pub fn archive(url: &str, sha256: Option<&str>, dest: &Path) -> anyhow::Result<(PathBuf, String)> {
    let data = download(url)?;
    let sum = sha256_hex(&data);
    if let Some(want) = sha256 {
        if !want.eq_ignore_ascii_case(&sum) {
            anyhow::bail!("{url}: its sha256 is {sum}, not {want} as the marketplace says");
        }
    }
    std::fs::create_dir_all(dest)?;
    let zip = dest.join("plugin.zip");
    std::fs::write(&zip, &data)?;
    let out = dest.join("unpacked");
    std::fs::create_dir_all(&out)?;
    let mut tried = vec![];
    let mut unpacked = false;
    for (prog, args) in [("unzip", vec!["-q", "-o"]), ("tar", vec!["-xf"])] {
        let mut c = Command::new(prog);
        c.args(&args).arg(&zip);
        if prog == "unzip" {
            c.arg("-d").arg(&out);
        } else {
            c.arg("-C").arg(&out);
        }
        match run(c, Duration::from_secs(120)) {
            Ok((0, _, _)) => {
                unpacked = true;
                break;
            }
            Ok((_, _, e)) => tried.push(format!("{prog}: {}", e.trim())),
            Err(e) => tried.push(format!("{prog}: {e}")),
        }
    }
    let _ = std::fs::remove_file(&zip);
    if !unpacked {
        anyhow::bail!("could not unpack {url} ({})", tried.join("; "));
    }
    // Nothing may land outside the folder (a zip can name ../ paths; unzip and tar refuse them, but check).
    Ok((single_child(&out), sum[..12].to_string()))
}

/// Fetch an npm package with `npm pack --ignore-scripts` and unpack it into `dest`. Returns the package folder and
/// its version.
pub fn npm(
    package: &str,
    version: Option<&str>,
    registry: Option<&str>,
    dest: &Path,
) -> anyhow::Result<(PathBuf, Option<String>)> {
    std::fs::create_dir_all(dest)?;
    let spec = match version {
        Some(v) => format!("{package}@{v}"),
        None => package.to_string(),
    };
    let mut c = Command::new(leeway_core::util::program(if cfg!(windows) { "npm.cmd" } else { "npm" }));
    c.args(["pack", "--ignore-scripts", "--silent", "--pack-destination"]).arg(dest).arg(&spec);
    if let Some(r) = registry {
        c.arg("--registry").arg(r);
    }
    let (code, out, err) =
        run(c, Duration::from_secs(300)).map_err(|e| anyhow::anyhow!("npm pack {spec}: {e} (is npm installed?)"))?;
    if code != 0 {
        anyhow::bail!("npm pack {spec} failed: {}", err.trim().lines().last().unwrap_or(""));
    }
    let file = out.trim().lines().last().unwrap_or("").trim().to_string();
    let tgz = dest.join(&file);
    if file.is_empty() || !tgz.is_file() {
        anyhow::bail!("npm pack {spec} made no package file");
    }
    let mut c = Command::new("tar");
    c.arg("-xzf").arg(&tgz).arg("-C").arg(dest);
    let (code, _, err) = run(c, Duration::from_secs(120))?;
    let _ = std::fs::remove_file(&tgz);
    if code != 0 {
        anyhow::bail!("unpacking {file} failed: {}", err.trim());
    }
    let dir = dest.join("package");
    let v = crate::util::read_json(&dir.join("package.json"))
        .ok()
        .and_then(|p| p.get("version").and_then(|v| v.as_str()).map(str::to_string));
    Ok((dir, v))
}

/// The one folder inside `dir`, when it holds exactly one entry and that is a folder; else `dir`.
fn single_child(dir: &Path) -> PathBuf {
    let entries: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
    match entries.as_slice() {
        [only] if only.is_dir() => only.clone(),
        _ => dir.to_path_buf(),
    }
}
