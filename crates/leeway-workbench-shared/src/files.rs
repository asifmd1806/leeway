//! The open session's files, for the Files view that workbenches share: list a folder, read a file, save it, find
//! files by name. The window names a file by a root (one of the session's folders, see [`roots`]) and a path inside
//! it, never by an absolute path, and nothing outside the roots can be read or written, links included.
//!
//! Every root lives on a [`Host`]. [`Local`] is this computer. [`Remote`] is another computer, where each operation
//! is one short POSIX `sh` script run through an [`Exec`]; [`Ssh`] runs it over `ssh`. A project folder of kind
//! `ssh` gets a remote root, so its files are read and written on that computer, not here. (Projects can't hold SSH
//! folders yet; this is ready for when they can.) Anything that can run a script on the other computer with some
//! input and give back what it printed can be an [`Exec`], so a shared remote layer only needs to implement that.
//!
//! A file's `version` is a hash of its bytes. Saving passes the version it was read at; when the file has changed
//! on disk since, the save is refused (`conflict`) unless it is forced, so the agent's edits are not overwritten by
//! a stale copy. Text is sent to the window with `\n` line endings and `crlf` set when the file used `\r\n`, which
//! saving puts back.

use leeway_core::project::Folder;
use serde::Serialize;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

type Res<T> = Result<T, String>;

/// The largest file the view opens, in bytes.
pub const READ_LIMIT: usize = 4 * 1024 * 1024;
/// Entries listed from one folder.
pub const LIST_LIMIT: usize = 5000;
/// Files looked at when finding files by name.
pub const WALK_LIMIT: usize = 50_000;
/// Matches returned when finding files by name.
pub const FIND_LIMIT: usize = 100;
/// Folders skipped when finding files by name: they are big and rarely what is wanted. They still list.
pub const SKIPPED: &[&str] = &[".git", "node_modules", "target", ".venv", "__pycache__", "dist", "build"];

/// One entry of a folder.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Entry {
    pub name: String,
    /// `dir`, `file` or `other` (a socket, a device, a broken link).
    pub kind: String,
    /// It is a symbolic link (to a folder or a file, as `kind` says).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub link: bool,
    /// Bytes, for files, when the host reports it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Listing {
    pub entries: Vec<Entry>,
    /// More entries than [`LIST_LIMIT`]: the rest were left out.
    pub truncated: bool,
}

/// A file's first bytes, up to the limit asked for, and its whole size.
#[derive(Debug)]
pub struct Blob {
    pub bytes: Vec<u8>,
    pub size: u64,
}

/// Where a root's files are: this computer or another one.
pub trait Host: Send + Sync {
    /// `local`, or `ssh` and the host.
    fn label(&self) -> String;
    /// The folder `root/rel`. `rel` is checked components (see [`components`]); empty for the root itself.
    fn list(&self, root: &str, rel: &[String]) -> Res<Listing>;
    /// The file `root/rel`, up to `limit` bytes.
    fn read(&self, root: &str, rel: &[String], limit: usize) -> Res<Blob>;
    /// Replace the contents of the existing file `root/rel`.
    fn write(&self, root: &str, rel: &[String], bytes: &[u8]) -> Res<()>;
    /// Files under the root, as paths with `/`, skipping [`SKIPPED`] folders; at most `cap`, and whether there were
    /// more.
    fn walk(&self, root: &str, cap: usize) -> Res<(Vec<String>, bool)>;
    /// The file `root/rel` on this computer, checked like [`Host::read`], for reading a part at a time (a video the
    /// window seeks in). None: the host is another computer, so the file is read with [`Host::read`].
    fn local_file(&self, _root: &str, _rel: &[String]) -> Res<Option<PathBuf>> {
        Ok(None)
    }
    /// Copy `root/from` (a file, or a folder with all it holds) into the folder `to_root/to` on the same host, under
    /// the first of `names` that is free there; the name it took. Links inside a copied folder are copied as links.
    fn copy(&self, root: &str, from: &[String], to_root: &str, to: &[String], names: &[String]) -> Res<String>;
}

/// A path from the window, `a/b/c.rs`, as its components. Absolute paths, `..`, `.`, empty parts, backslashes and
/// drive letters are refused, so a path can only name something inside its root (links are checked by the host).
pub fn components(path: &str) -> Res<Vec<String>> {
    let path = path.trim().trim_end_matches('/');
    if path.is_empty() {
        return Ok(vec![]);
    }
    if path.starts_with('/') {
        return Err(format!("{path} is not a path inside the folder"));
    }
    path.split('/')
        .map(|c| {
            if c.is_empty() || c == "." || c == ".." || c.contains('\\') || c.contains(':') || c.contains('\0') {
                Err(format!("{path} is not a path inside the folder"))
            } else {
                Ok(c.to_string())
            }
        })
        .collect()
}

fn sort(entries: &mut [Entry]) {
    entries.sort_by(|a, b| {
        (a.kind != "dir")
            .cmp(&(b.kind != "dir"))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
}

// ---- this computer --------------------------------------------------------------------------------------------------

/// This computer's files.
pub struct Local;

impl Local {
    /// The root resolved, and `root/rel` resolved and checked to be inside it.
    fn resolve(root: &str, rel: &[String]) -> Res<(PathBuf, PathBuf)> {
        let base = std::fs::canonicalize(root).map_err(|_| format!("{root} doesn't exist"))?;
        let mut p = base.clone();
        for c in rel {
            p.push(c);
        }
        let shown = rel.join("/");
        let real = std::fs::canonicalize(&p).map_err(|_| format!("{shown} doesn't exist"))?;
        if !real.starts_with(&base) {
            return Err(format!("{shown} leads outside the folder"));
        }
        Ok((base, real))
    }
}

impl Host for Local {
    fn label(&self) -> String {
        "local".into()
    }

    fn list(&self, root: &str, rel: &[String]) -> Res<Listing> {
        let (_, dir) = Local::resolve(root, rel)?;
        if !dir.is_dir() {
            return Err(format!("{} is not a folder", rel.join("/")));
        }
        let mut entries = vec![];
        let mut truncated = false;
        for e in std::fs::read_dir(&dir).map_err(|e| format!("could not list {}: {e}", dir.display()))? {
            let Ok(e) = e else { continue };
            if entries.len() >= LIST_LIMIT {
                truncated = true;
                break;
            }
            let link = e.file_type().map(|t| t.is_symlink()).unwrap_or(false);
            // Follow links for the kind, so a link to a folder opens like one.
            let meta = std::fs::metadata(e.path()).ok();
            let kind = match &meta {
                Some(m) if m.is_dir() => "dir",
                Some(m) if m.is_file() => "file",
                _ => "other",
            };
            entries.push(Entry {
                name: e.file_name().to_string_lossy().to_string(),
                kind: kind.into(),
                link,
                size: meta.filter(|m| m.is_file()).map(|m| m.len()),
            });
        }
        sort(&mut entries);
        Ok(Listing { entries, truncated })
    }

    fn read(&self, root: &str, rel: &[String], limit: usize) -> Res<Blob> {
        use std::io::Read;
        let (_, file) = Local::resolve(root, rel)?;
        let meta = std::fs::metadata(&file).map_err(|e| format!("could not read {}: {e}", rel.join("/")))?;
        if !meta.is_file() {
            return Err(format!("{} is not a file", rel.join("/")));
        }
        let mut bytes = vec![];
        std::fs::File::open(&file)
            .and_then(|f| f.take(limit as u64).read_to_end(&mut bytes))
            .map_err(|e| format!("could not read {}: {e}", rel.join("/")))?;
        Ok(Blob { bytes, size: meta.len() })
    }

    fn local_file(&self, root: &str, rel: &[String]) -> Res<Option<PathBuf>> {
        let (_, file) = Local::resolve(root, rel)?;
        if !file.is_file() {
            return Err(format!("{} is not a file", rel.join("/")));
        }
        Ok(Some(file))
    }

    fn write(&self, root: &str, rel: &[String], bytes: &[u8]) -> Res<()> {
        let (_, file) = Local::resolve(root, rel)?;
        if !file.is_file() {
            return Err(format!("{} is not a file", rel.join("/")));
        }
        // In place, so the file keeps its permissions, owner and hard links.
        std::fs::write(&file, bytes).map_err(|e| format!("could not save {}: {e}", rel.join("/")))
    }

    fn copy(&self, root: &str, from: &[String], to_root: &str, to: &[String], names: &[String]) -> Res<String> {
        let (_, src) = Local::resolve(root, from)?;
        let (_, dir) = Local::resolve(to_root, to)?;
        if !dir.is_dir() {
            return Err(format!("{} is not a folder", to.join("/")));
        }
        if src.is_dir() && dir.starts_with(&src) {
            return Err("a folder can't be pasted inside itself".into());
        }
        let name = names
            .iter()
            .find(|n| std::fs::symlink_metadata(dir.join(n)).is_err())
            .ok_or("there are too many copies there already")?;
        copy_tree(&src, &dir.join(name)).map_err(|e| format!("could not paste {name}: {e}"))?;
        Ok(name.clone())
    }

    fn walk(&self, root: &str, cap: usize) -> Res<(Vec<String>, bool)> {
        let (base, _) = Local::resolve(root, &[])?;
        let mut out = vec![];
        let mut stack = vec![(base.clone(), String::new())];
        while let Some((dir, prefix)) = stack.pop() {
            let Ok(rd) = std::fs::read_dir(&dir) else { continue };
            let mut names: Vec<_> = rd.filter_map(Result::ok).collect();
            names.sort_by_key(|e| e.file_name());
            for e in names.into_iter().rev() {
                let name = e.file_name().to_string_lossy().to_string();
                let Ok(t) = e.file_type() else { continue };
                let path = if prefix.is_empty() { name.clone() } else { format!("{prefix}/{name}") };
                if t.is_dir() {
                    // Links to folders are not followed here, so a walk can't loop or leave the root.
                    if !SKIPPED.contains(&name.as_str()) {
                        stack.push((e.path(), path));
                    }
                } else if t.is_file() || t.is_symlink() {
                    if out.len() >= cap {
                        return Ok((out, true));
                    }
                    out.push(path);
                }
            }
        }
        Ok((out, false))
    }
}

/// `src` copied to `dst`, which doesn't exist yet: a file, or a folder and all it holds. Links inside a folder are
/// copied as links (left out where the system can't make one), so a copy never reaches outside what was copied.
fn copy_tree(src: &Path, dst: &Path) -> std::io::Result<()> {
    if !src.is_dir() {
        return std::fs::copy(src, dst).map(|_| ());
    }
    std::fs::create_dir(dst)?;
    for e in std::fs::read_dir(src)? {
        let e = e?;
        let t = e.file_type()?;
        let to = dst.join(e.file_name());
        if t.is_symlink() {
            #[cfg(unix)]
            std::os::unix::fs::symlink(std::fs::read_link(e.path())?, &to)?;
        } else if t.is_dir() {
            copy_tree(&e.path(), &to)?;
        } else {
            std::fs::copy(e.path(), &to)?;
        }
    }
    Ok(())
}

/// The names a pasted `name` may take, in order: its own, then `stem copy.ext`, `stem copy 2.ext` and so on (a folder,
/// or a name like `.env`, keeps no extension apart).
pub fn copy_names(name: &str, dir: bool) -> Vec<String> {
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) if !dir && !stem.is_empty() => (stem, format!(".{ext}")),
        _ => (name, String::new()),
    };
    let mut out = vec![name.to_string(), format!("{stem} copy{ext}")];
    out.extend((2..100).map(|n| format!("{stem} copy {n}{ext}")));
    out
}

// ---- another computer -----------------------------------------------------------------------------------------------

/// Runs a POSIX `sh` script on another computer: `sh -c SCRIPT sh ARGS...`, with `stdin` as its input, returning what
/// it printed. An error carries what it printed on stderr.
pub trait Exec: Send + Sync {
    fn label(&self) -> String;
    fn run(&self, script: &str, args: &[&str], stdin: &[u8]) -> Res<Vec<u8>>;
}

/// `s` quoted for a POSIX shell.
pub fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

fn run_command(mut c: Command, stdin: &[u8]) -> Res<Vec<u8>> {
    let mut child = c
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("could not start {:?}: {e}", c.get_program()))?;
    let mut input = child.stdin.take();
    let data = stdin.to_vec();
    let feeder = std::thread::spawn(move || {
        if let Some(i) = input.as_mut() {
            let _ = i.write_all(&data);
        }
    });
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let _ = feeder.join();
    if !out.status.success() {
        let why = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if why.is_empty() { format!("the command exited with {}", out.status) } else { why });
    }
    Ok(out.stdout)
}

/// Runs scripts over `ssh` (as the `ssh` on this computer takes `host`: `user@name`, or a name from `~/.ssh/config`).
/// It never asks for a password: keys or an agent must be set up.
pub struct Ssh {
    pub host: String,
}

impl Ssh {
    /// The `ssh` command for one script.
    pub fn command(&self, script: &str, args: &[&str]) -> Command {
        let mut remote = format!("sh -c {} sh", sh_quote(script));
        for a in args {
            remote.push(' ');
            remote.push_str(&sh_quote(a));
        }
        // Leeway's ssh options (Settings > SSH hosts: its config file, a password host's password program).
        let mut c = leeway_host::ssh::command(&self.host, false);
        c.args(["--", &self.host, &remote]);
        c
    }
}

impl Exec for Ssh {
    fn label(&self) -> String {
        format!("ssh {}", self.host)
    }
    fn run(&self, script: &str, args: &[&str], stdin: &[u8]) -> Res<Vec<u8>> {
        run_command(self.command(script, args), stdin).map_err(|e| format!("{}: {e}", self.host))
    }
}

/// Resolves `$1` (the root) and `$2` (a path inside it) with links followed, and stops unless the target is inside
/// the root. Leaves `root` and `t` (the target) set.
const RESOLVE: &str = r#"
root=$(cd -P -- "$1" 2>/dev/null && pwd -P) || { echo "$1 doesn't exist" >&2; exit 3; }
rel=$2
t=$root${rel:+/$rel}
if [ -d "$t" ]; then
  d=$(cd -P -- "$t" && pwd -P) || exit 3
  case "$d/" in "$root"/*) ;; *) echo "$rel leads outside the folder" >&2; exit 5 ;; esac
  t=$d
else
  case "$rel" in */*) dir=${rel%/*}; base=${rel##*/} ;; *) dir=; base=$rel ;; esac
  d=$(cd -P -- "$root${dir:+/$dir}" 2>/dev/null && pwd -P) || { echo "$rel doesn't exist" >&2; exit 3; }
  case "$d/" in "$root"/*) ;; *) echo "$rel leads outside the folder" >&2; exit 5 ;; esac
  t=$d/$base
  [ -e "$t" ] || [ -L "$t" ] || { echo "$rel doesn't exist" >&2; exit 3; }
  if [ -L "$t" ]; then echo "$rel is a link; open the file it points to" >&2; exit 5; fi
fi
"#;

const LIST: &str = r#"
[ -d "$t" ] || { echo "$rel is not a folder" >&2; exit 4; }
cd -P -- "$t" || exit 3
for f in .* *; do
  case "$f" in .|..) continue ;; esac
  [ -e "$f" ] || [ -L "$f" ] || continue
  if [ -d "$f" ]; then k=dir; elif [ -f "$f" ]; then k=file; else k=other; fi
  if [ -L "$f" ]; then l=1; else l=0; fi
  printf '%s\t%s\t%s\0' "$k" "$l" "$f"
done
"#;

const READ: &str = r#"
[ -f "$t" ] || { echo "$rel is not a file" >&2; exit 4; }
size=$(wc -c < "$t") || exit 4
printf '%s\n' $size
head -c "$3" < "$t"
"#;

const WRITE: &str = r#"
[ -f "$t" ] || { echo "$rel is not a file" >&2; exit 4; }
cat > "$t"
"#;

/// After [`RESOLVE`] found the source (`$1`, `$2`): resolves the folder to paste into (`$3`, `$4`) the same way, and
/// copies the source into it under the first name of the rest that is free there, printing it.
const COPY: &str = r#"
src=$t
shift 2
"#;
const COPY_INTO: &str = r#"
[ -d "$t" ] || { echo "$rel is not a folder" >&2; exit 4; }
if [ -d "$src" ]; then case "$t/" in "$src"/*) echo "a folder can't be pasted inside itself" >&2; exit 5 ;; esac; fi
shift 2
for n in "$@"; do
  if [ ! -e "$t/$n" ] && [ ! -L "$t/$n" ]; then
    cp -RP -- "$src" "$t/$n" || exit 4
    printf '%s' "$n"
    exit 0
  fi
done
echo "there are too many copies there already" >&2
exit 4
"#;

fn walk_script() -> String {
    let prune = SKIPPED.iter().map(|n| format!("-name {}", sh_quote(n))).collect::<Vec<_>>().join(" -o ");
    format!(
        r#"
cd -P -- "$1" 2>/dev/null || {{ echo "$1 doesn't exist" >&2; exit 3; }}
find . \( {prune} \) -prune -o \( -type f -o -type l \) -print | head -n "$2"
"#
    )
}

/// Another computer's files, through an [`Exec`].
pub struct Remote<E: Exec> {
    pub exec: E,
}

impl<E: Exec> Remote<E> {
    fn run(&self, op: &str, root: &str, rel: &[String], extra: &[&str], stdin: &[u8]) -> Res<Vec<u8>> {
        let script = format!("{RESOLVE}{op}");
        let rel = rel.join("/");
        let mut args = vec![root, rel.as_str()];
        args.extend_from_slice(extra);
        self.exec.run(&script, &args, stdin)
    }
}

impl<E: Exec> Host for Remote<E> {
    fn label(&self) -> String {
        self.exec.label()
    }

    fn list(&self, root: &str, rel: &[String]) -> Res<Listing> {
        let out = self.run(LIST, root, rel, &[], &[])?;
        let mut entries = vec![];
        let mut truncated = false;
        for rec in out.split(|b| *b == 0).filter(|r| !r.is_empty()) {
            let rec = String::from_utf8_lossy(rec);
            let mut parts = rec.splitn(3, '\t');
            let (Some(kind), Some(link), Some(name)) = (parts.next(), parts.next(), parts.next()) else { continue };
            if entries.len() >= LIST_LIMIT {
                truncated = true;
                break;
            }
            entries.push(Entry { name: name.to_string(), kind: kind.to_string(), link: link == "1", size: None });
        }
        sort(&mut entries);
        Ok(Listing { entries, truncated })
    }

    fn read(&self, root: &str, rel: &[String], limit: usize) -> Res<Blob> {
        let limit = limit.to_string();
        let out = self.run(READ, root, rel, &[&limit], &[])?;
        let nl = out.iter().position(|b| *b == b'\n').ok_or("the other computer gave no size")?;
        let size = String::from_utf8_lossy(&out[..nl])
            .trim()
            .parse()
            .map_err(|_| "the other computer gave no size".to_string())?;
        Ok(Blob { bytes: out[nl + 1..].to_vec(), size })
    }

    fn write(&self, root: &str, rel: &[String], bytes: &[u8]) -> Res<()> {
        self.run(WRITE, root, rel, &[], bytes).map(|_| ())
    }

    fn copy(&self, root: &str, from: &[String], to_root: &str, to: &[String], names: &[String]) -> Res<String> {
        let script = format!("{RESOLVE}{COPY}{RESOLVE}{COPY_INTO}");
        let (from, to) = (from.join("/"), to.join("/"));
        let mut args = vec![root, from.as_str(), to_root, to.as_str()];
        args.extend(names.iter().map(String::as_str));
        let out = self.exec.run(&script, &args, &[])?;
        Ok(String::from_utf8_lossy(&out).to_string())
    }

    fn walk(&self, root: &str, cap: usize) -> Res<(Vec<String>, bool)> {
        let n = (cap + 1).to_string();
        let out = self.exec.run(&walk_script(), &[root, &n], &[])?;
        let mut files: Vec<String> =
            String::from_utf8_lossy(&out).lines().filter_map(|l| l.strip_prefix("./")).map(str::to_string).collect();
        let more = files.len() > cap;
        files.truncate(cap);
        Ok((files, more))
    }
}

// ---- the session's roots and the window's commands ------------------------------------------------------------------

/// One of the session's folders, as the window lists it.
#[derive(Clone, Debug, Serialize)]
pub struct RootInfo {
    pub id: usize,
    /// The folder's own name.
    pub name: String,
    /// Where it is: a path, or `host:path`.
    pub label: String,
    /// `working` (the session's working folder) or `source`.
    pub role: String,
    /// `local`, or `ssh host`.
    pub host: String,
}

/// A root: a folder on a host.
pub struct Root {
    pub info: RootInfo,
    pub path: String,
    pub host: Box<dyn Host>,
}

/// The session's roots: its working folder, then its source folders (a folder listed twice once). `folders` are the
/// project's folders when the session has a project, otherwise its working folder and source folders, local.
pub fn roots(folders: &[(Folder, &str)]) -> Vec<Root> {
    let mut out: Vec<Root> = vec![];
    for (f, role) in folders {
        let label = f.label();
        if out.iter().any(|r| r.info.label == label) {
            continue;
        }
        let (path, host): (String, Box<dyn Host>) = match f {
            Folder::Local { path } => (path.display().to_string(), Box::new(Local)),
            Folder::Ssh { host, path } => (path.clone(), Box::new(Remote { exec: Ssh { host: host.clone() } })),
        };
        let name = Path::new(path.trim_end_matches(['/', '\\']))
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| path.clone());
        let info = RootInfo { id: out.len(), name, label, role: role.to_string(), host: host.label() };
        out.push(Root { info, path, host });
    }
    out
}

/// A 64-bit FNV-1a hash of a file's bytes, as hex: its version.
pub fn version(bytes: &[u8]) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}")
}

/// A file as the view opens it.
#[derive(Clone, Debug, Serialize)]
pub struct Opened {
    pub path: String,
    pub size: u64,
    pub version: String,
    /// The text, with `\n` line endings. None for a file the view doesn't open as text.
    pub text: Option<String>,
    /// The file used `\r\n` line endings.
    pub crlf: bool,
    /// Why there is no text: `binary`, `too_large` or `not_utf8`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// What a save did.
#[derive(Clone, Debug, Serialize)]
pub struct Saved {
    pub saved: bool,
    /// The file changed on disk since it was read at the version given, so nothing was written.
    pub conflict: bool,
    /// The file's version now.
    pub version: String,
}

/// A match when finding files by name.
#[derive(Clone, Debug, Serialize)]
pub struct Found {
    pub root: usize,
    pub path: String,
}

fn root(roots: &[Root], id: usize) -> Res<&Root> {
    roots.get(id).ok_or_else(|| format!("no folder {id} in this session"))
}

pub fn list(roots: &[Root], id: usize, path: &str) -> Res<Listing> {
    let r = root(roots, id)?;
    r.host.list(&r.path, &components(path)?)
}

pub fn read(roots: &[Root], id: usize, path: &str) -> Res<Opened> {
    let r = root(roots, id)?;
    let rel = components(path)?;
    if rel.is_empty() {
        return Err("give a file".into());
    }
    let blob = r.host.read(&r.path, &rel, READ_LIMIT + 1)?;
    let mut o = Opened {
        path: rel.join("/"),
        size: blob.size,
        version: version(&blob.bytes),
        text: None,
        crlf: false,
        reason: None,
    };
    if blob.size as usize > READ_LIMIT || blob.bytes.len() > READ_LIMIT {
        o.reason = Some("too_large".into());
    } else if blob.bytes[..blob.bytes.len().min(8000)].contains(&0) {
        o.reason = Some("binary".into());
    } else {
        match String::from_utf8(blob.bytes) {
            Ok(t) => {
                o.crlf = t.contains("\r\n");
                o.text = Some(if o.crlf { t.replace("\r\n", "\n") } else { t });
            }
            Err(_) => o.reason = Some("not_utf8".into()),
        }
    }
    Ok(o)
}

/// The largest PDF the viewer opens: [`pdf`] refuses bigger ones.
pub const PDF_LIMIT: usize = 64 * 1024 * 1024;

/// Whether `bytes` start like a PDF: `%PDF-` within the first kilobyte (some files have junk before it).
pub fn looks_like_pdf(bytes: &[u8]) -> bool {
    bytes[..bytes.len().min(1024)].windows(5).any(|w| w == b"%PDF-")
}

/// A PDF's bytes, for the viewer: the whole file, up to [`PDF_LIMIT`].
pub fn pdf(roots: &[Root], id: usize, path: &str) -> Res<Vec<u8>> {
    let r = root(roots, id)?;
    let rel = components(path)?;
    if rel.is_empty() {
        return Err("give a file".into());
    }
    let blob = r.host.read(&r.path, &rel, PDF_LIMIT + 1)?;
    if blob.size as usize > PDF_LIMIT || blob.bytes.len() > PDF_LIMIT {
        return Err(format!("{path} is over {} MB, too big to show here", PDF_LIMIT >> 20));
    }
    if !looks_like_pdf(&blob.bytes) {
        return Err(format!("{path} isn't a PDF"));
    }
    Ok(blob.bytes)
}

/// The type a picture, recording or video is served as, by its name's extension; None for anything else, which the
/// window doesn't preview as media (PDFs have their own viewer, see [`pdf`]).
pub fn media_type(name: &str) -> Option<&'static str> {
    let ext = name.rsplit_once('.')?.1.to_ascii_lowercase();
    Some(match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" | "jfif" | "pjpeg" | "pjp" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "bmp" => "image/bmp",
        "ico" | "cur" => "image/x-icon",
        "svg" => "image/svg+xml",
        "apng" => "image/apng",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "ogg" | "oga" => "audio/ogg",
        "opus" => "audio/opus",
        "m4a" => "audio/mp4",
        "aac" => "audio/aac",
        "flac" => "audio/flac",
        "weba" => "audio/webm",
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "ogv" => "video/ogg",
        "mov" => "video/quicktime",
        _ => return None,
    })
}

/// An absolute path (as the agent writes it in a reply) as one of the roots and the path inside it, when it is in
/// one: `/home/me/app/docs/a.png` with the root `/home/me/app` is root 0's `docs/a.png`. The deepest root wins.
pub fn locate(roots: &[Root], abs: &str) -> Option<(usize, String)> {
    let norm = |p: &str| p.replace('\\', "/").trim_end_matches('/').to_string();
    let want = norm(abs);
    let canon = std::fs::canonicalize(abs).ok().map(|p| norm(&p.to_string_lossy()));
    let mut best: Option<(usize, String, usize)> = None;
    for r in roots {
        let mut bases = vec![norm(&r.path)];
        if r.info.host == "local" {
            if let Ok(c) = std::fs::canonicalize(&r.path) {
                bases.push(norm(&c.to_string_lossy()));
            }
        }
        for base in &bases {
            if base.is_empty() {
                continue;
            }
            for p in [Some(&want), canon.as_ref()].into_iter().flatten() {
                let Some(rest) = p.strip_prefix(base.as_str()).and_then(|r| r.strip_prefix('/')) else { continue };
                if components(rest).is_ok() && best.as_ref().is_none_or(|b| base.len() > b.2) {
                    best = Some((r.info.id, rest.to_string(), base.len()));
                }
            }
        }
    }
    best.map(|(id, rel, _)| (id, rel))
}

/// Save `text` to an existing file. `base` is the version it was read at; unless `force`, a file that has changed
/// since is left alone and the answer says `conflict`.
pub fn save(roots: &[Root], id: usize, path: &str, text: &str, crlf: bool, base: &str, force: bool) -> Res<Saved> {
    let r = root(roots, id)?;
    let rel = components(path)?;
    if rel.is_empty() {
        return Err("give a file".into());
    }
    let now = r.host.read(&r.path, &rel, READ_LIMIT + 1)?;
    let current = version(&now.bytes);
    if !force && current != base {
        return Ok(Saved { saved: false, conflict: true, version: current });
    }
    let text = if crlf { text.replace("\r\n", "\n").replace('\n', "\r\n") } else { text.to_string() };
    r.host.write(&r.path, &rel, text.as_bytes())?;
    Ok(Saved { saved: true, conflict: false, version: version(text.as_bytes()) })
}

/// Paste: copy `from` in root `id` into the folder `to` of root `to_id`, as [`copy_names`] names it; the copy's path.
/// Both roots must be on the same computer. `dir`: the source is a folder (it only changes how copies are named).
pub fn copy(roots: &[Root], id: usize, from: &str, to_id: usize, to: &str, dir: bool) -> Res<String> {
    let (r, t) = (root(roots, id)?, root(roots, to_id)?);
    if r.info.host != t.info.host {
        return Err("files can't be pasted from one computer to another".into());
    }
    let (from, to) = (components(from)?, components(to)?);
    let name = from.last().cloned().unwrap_or_else(|| r.info.name.clone());
    let took = r.host.copy(&r.path, &from, &t.path, &to, &copy_names(&name, dir))?;
    Ok(to.iter().chain([&took]).cloned().collect::<Vec<_>>().join("/"))
}

/// How well `name` matches `query`: the letters of the query in order (ignoring case), better when they are in the
/// file's own name, together, and at the start of a word. None when they are not all there.
pub fn score(path: &str, query: &str) -> Option<i64> {
    let q: Vec<char> = query.to_lowercase().chars().filter(|c| !c.is_whitespace()).collect();
    if q.is_empty() {
        return Some(0);
    }
    let p: Vec<char> = path.to_lowercase().chars().collect();
    let name_at = path.rfind('/').map(|i| path[..=i].chars().count()).unwrap_or(0);
    let mut score = 0i64;
    let mut qi = 0;
    let mut last: Option<usize> = None;
    for (i, c) in p.iter().enumerate() {
        if qi < q.len() && *c == q[qi] {
            score += 1;
            if i >= name_at {
                score += 3;
            }
            if last == Some(i.wrapping_sub(1)) {
                score += 4;
            }
            if i == 0 || matches!(p[i - 1], '/' | '_' | '-' | '.' | ' ') {
                score += 5;
            }
            last = Some(i);
            qi += 1;
        }
    }
    if qi < q.len() {
        return None;
    }
    Some(score * 10 - p.len() as i64)
}

/// Files whose paths match `query`, best first, across every root.
pub fn find(roots: &[Root], query: &str) -> Res<(Vec<Found>, bool)> {
    let mut scored = vec![];
    let mut more = false;
    for r in roots {
        let (files, cut) = r.host.walk(&r.path, WALK_LIMIT)?;
        more |= cut;
        for f in files {
            if let Some(s) = score(&f, query) {
                scored.push((s, r.info.id, f));
            }
        }
    }
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.2.cmp(&b.2)));
    let found = scored.into_iter().take(FIND_LIMIT).map(|(_, root, path)| Found { root, path }).collect();
    Ok((found, more))
}

// ---- @ mentions in the message box -------------------------------------------------------------------------------

/// Suggestions the message box's @ menu shows at once.
pub const MENTION_LIMIT: usize = 50;

/// One suggestion of the message box's @ menu: a file, or a folder that holds files.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Mention {
    pub root: usize,
    /// The path inside the root, with `/`; a folder's ends with `/`.
    pub path: String,
    /// `file` or `dir`.
    pub kind: String,
    /// What goes after the `@` in the message: the path itself in the working folder, where the agent runs, and the
    /// whole path (or `host:path`) in a source folder. Quoted when it holds a space.
    pub insert: String,
}

/// How well a path matches what was typed after `@`. What's in the file's (or folder's) own name counts far more than
/// the same letters spread over its folders, so `@composer` finds `Composer.tsx` before `components/terminal/`:
/// the query inside the name, then its letters in order in the name, then inside the path, then spread over it.
fn mention_score(path: &str, query: &str) -> Option<i64> {
    let q = query.to_lowercase();
    let p = path.to_lowercase();
    let name = p.rsplit('/').next().unwrap_or(&p);
    let tier = if name.contains(&q) {
        if name.starts_with(&q) {
            5
        } else {
            4
        }
    } else if score(name, &q).is_some() {
        3
    } else if p.contains(&q) {
        2
    } else if score(&p, &q).is_some() {
        1
    } else {
        return None;
    };
    Some(tier * 1_000_000 + score(&p, &q).unwrap_or(0).clamp(-999_999, 999_999))
}

/// The @ menu's suggestions for `query` among the roots' walked `files` (one list per root, in root order), best
/// first. With no query, the files and folders nearest the top of each folder come first.
pub fn mentions(
    roots: &[RootInfo],
    paths: &[String],
    files: &[Vec<String>],
    query: &str,
    limit: usize,
) -> Vec<Mention> {
    let q = query.trim();
    let mut scored: Vec<(i64, usize, usize, String, bool)> = vec![];
    for (i, list) in files.iter().enumerate() {
        let mut dirs = std::collections::BTreeSet::new();
        for f in list {
            let mut at = 0;
            while let Some(j) = f[at..].find('/') {
                dirs.insert(&f[..at + j]);
                at += j + 1;
            }
        }
        let mut add = |path: &str, dir: bool| {
            let shown = if dir { format!("{path}/") } else { path.to_string() };
            let s = if q.is_empty() { Some(0) } else { mention_score(path, q) };
            if let Some(s) = s {
                // A folder needs a slightly better match than a file of the same name to come first.
                scored.push((if dir { s - 5 } else { s }, path.matches('/').count(), i, shown, dir));
            }
        };
        for d in dirs {
            add(d, true);
        }
        for f in list {
            add(f, false);
        }
    }
    if q.is_empty() {
        scored.sort_by(|a, b| a.1.cmp(&b.1).then(a.2.cmp(&b.2)).then(b.4.cmp(&a.4)).then_with(|| a.3.cmp(&b.3)));
    } else {
        scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.2.cmp(&b.2)).then_with(|| a.3.cmp(&b.3)));
    }
    scored
        .into_iter()
        .take(limit)
        .map(|(_, _, root, path, dir)| {
            let info = &roots[root];
            let full = if info.role == "working" {
                path.clone()
            } else {
                let base = if info.host == "local" { paths[root].as_str() } else { info.label.as_str() };
                format!("{}/{path}", base.trim_end_matches('/'))
            };
            let insert =
                if full.chars().any(char::is_whitespace) { format!("\"{}\"", full.replace('"', "\\\"")) } else { full };
            Mention { root, path, kind: if dir { "dir" } else { "file" }.into(), insert }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree() -> tempfile::TempDir {
        let tmp = tempfile::tempdir().unwrap();
        let w = |p: &str, s: &str| {
            let f = tmp.path().join("work").join(p);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, s).unwrap();
        };
        w("src/main.rs", "fn main() {}\n");
        w("src/lib/parse.rs", "pub fn parse() {}\r\nfn x() {}\r\n");
        w("README.md", "# Hi\n");
        w("Bin.dat", "a\0b");
        w("node_modules/pkg/index.js", "x");
        w(".hidden", "h");
        std::fs::write(tmp.path().join("secret.txt"), "outside").unwrap();
        tmp
    }

    fn local_roots(tmp: &tempfile::TempDir) -> Vec<Root> {
        roots(&[
            (Folder::local(tmp.path().join("work")), "working"),
            (Folder::local(tmp.path().join("work")), "source"),
        ])
    }

    #[test]
    fn a_pdf_is_read_whole_and_nothing_else_passes() {
        let tmp = tree();
        let doc = b"junk\n%PDF-1.7\n1 0 obj << >> endobj\n%%EOF\n";
        std::fs::write(tmp.path().join("work/paper.pdf"), doc).unwrap();
        let rs = local_roots(&tmp);
        assert_eq!(pdf(&rs, 0, "paper.pdf").unwrap(), doc);
        assert!(pdf(&rs, 0, "README.md").unwrap_err().contains("isn't a PDF"));
        assert!(pdf(&rs, 0, "../secret.txt").is_err());
        assert!(pdf(&rs, 0, "").is_err());
        assert!(!looks_like_pdf(b"%PD"));
    }

    #[test]
    fn paths_stay_inside() {
        assert_eq!(components("").unwrap(), Vec::<String>::new());
        assert_eq!(components("a/b.rs").unwrap(), ["a", "b.rs"]);
        assert_eq!(components("a/b/").unwrap(), ["a", "b"]);
        for bad in ["/etc/passwd", "a/../b", "..", "./a", "a//b", "a\\b", "C:/x", "a\0"] {
            assert!(components(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn lists_reads_and_saves_local_files() {
        let tmp = tree();
        let rs = local_roots(&tmp);
        assert_eq!(rs.len(), 1, "a folder given twice is one root");
        assert_eq!(
            (rs[0].info.name.as_str(), rs[0].info.role.as_str(), rs[0].info.host.as_str()),
            ("work", "working", "local")
        );

        let l = list(&rs, 0, "").unwrap();
        let names: Vec<_> = l.entries.iter().map(|e| (e.name.as_str(), e.kind.as_str())).collect();
        assert_eq!(
            names,
            [("node_modules", "dir"), ("src", "dir"), (".hidden", "file"), ("Bin.dat", "file"), ("README.md", "file")]
        );
        assert_eq!(l.entries[4].size, Some(5));
        assert_eq!(list(&rs, 0, "src").unwrap().entries[0].name, "lib");
        assert!(list(&rs, 0, "README.md").unwrap_err().contains("not a folder"));
        assert!(list(&rs, 3, "").unwrap_err().contains("no folder"));

        let o = read(&rs, 0, "src/lib/parse.rs").unwrap();
        assert!(o.crlf);
        assert_eq!(o.text.as_deref(), Some("pub fn parse() {}\nfn x() {}\n"));
        assert_eq!(read(&rs, 0, "Bin.dat").unwrap().reason.as_deref(), Some("binary"));
        assert!(read(&rs, 0, "").is_err());
        assert!(read(&rs, 0, "src").unwrap_err().contains("not a file"));
        assert!(read(&rs, 0, "../secret.txt").is_err());

        // A save at the version read goes through and keeps \r\n; a second one at the old version is refused.
        let s = save(&rs, 0, "src/lib/parse.rs", "pub fn parse() {}\n", true, &o.version, false).unwrap();
        assert!(s.saved && !s.conflict);
        let on_disk = std::fs::read(tmp.path().join("work/src/lib/parse.rs")).unwrap();
        assert_eq!(on_disk, b"pub fn parse() {}\r\n");
        assert_eq!(s.version, version(&on_disk));
        let again = save(&rs, 0, "src/lib/parse.rs", "changed\n", true, &o.version, false).unwrap();
        assert!(!again.saved && again.conflict);
        assert_eq!(again.version, s.version);
        assert!(save(&rs, 0, "src/lib/parse.rs", "forced\n", false, &o.version, true).unwrap().saved);
        assert_eq!(std::fs::read_to_string(tmp.path().join("work/src/lib/parse.rs")).unwrap(), "forced\n");
        assert!(save(&rs, 0, "src/new.rs", "x", false, "", true).is_err(), "only existing files are saved");
    }

    #[cfg(unix)]
    #[test]
    fn links_out_of_the_folder_are_refused() {
        let tmp = tree();
        let work = tmp.path().join("work");
        std::os::unix::fs::symlink(tmp.path().join("secret.txt"), work.join("out.txt")).unwrap();
        std::os::unix::fs::symlink(tmp.path(), work.join("up")).unwrap();
        std::os::unix::fs::symlink(work.join("README.md"), work.join("in.md")).unwrap();
        let rs = local_roots(&tmp);
        let l = list(&rs, 0, "").unwrap();
        let up = l.entries.iter().find(|e| e.name == "up").unwrap();
        assert_eq!((up.kind.as_str(), up.link), ("dir", true));
        assert!(read(&rs, 0, "out.txt").unwrap_err().contains("outside"));
        assert!(list(&rs, 0, "up").unwrap_err().contains("outside"));
        assert!(save(&rs, 0, "out.txt", "x", false, "", true).unwrap_err().contains("outside"));
        assert_eq!(read(&rs, 0, "in.md").unwrap().text.as_deref(), Some("# Hi\n"));
    }

    #[test]
    fn finds_files_by_name() {
        let tmp = tree();
        let rs = local_roots(&tmp);
        let (found, more) = find(&rs, "parse").unwrap();
        assert!(!more);
        assert_eq!(found[0].path, "src/lib/parse.rs");
        let (found, _) = find(&rs, "mrs").unwrap();
        assert_eq!(found[0].path, "src/main.rs");
        let (all, _) = find(&rs, "").unwrap();
        assert!(!all.iter().any(|f| f.path.starts_with("node_modules")), "big folders are skipped");
        assert!(score("src/main.rs", "zz").is_none());
        assert!(
            score("src/main.rs", "main").unwrap() > score("main/src.rs", "main").unwrap(),
            "the file's own name counts most"
        );
    }

    /// Runs the remote scripts with this computer's `sh`, as `ssh` would run them on another.
    #[cfg(unix)]
    struct LocalSh;

    #[cfg(unix)]
    impl Exec for LocalSh {
        fn label(&self) -> String {
            "sh".into()
        }
        fn run(&self, script: &str, args: &[&str], stdin: &[u8]) -> Res<Vec<u8>> {
            let mut c = Command::new("sh");
            c.arg("-c").arg(script).arg("sh").args(args);
            run_command(c, stdin)
        }
    }

    #[cfg(unix)]
    #[test]
    fn remote_scripts_behave_like_the_local_host() {
        let tmp = tree();
        let work = tmp.path().join("work");
        std::os::unix::fs::symlink(tmp.path().join("secret.txt"), work.join("out.txt")).unwrap();
        std::os::unix::fs::symlink(tmp.path(), work.join("up")).unwrap();
        std::fs::write(work.join("it's here.txt"), "quoted").unwrap();
        let root = work.display().to_string();
        let remote = Remote { exec: LocalSh };
        let r = |p: &str| components(p).unwrap();

        let l = remote.list(&root, &[]).unwrap();
        let local = Local.list(&root, &[]).unwrap();
        let strip =
            |l: &Listing| l.entries.iter().map(|e| (e.name.clone(), e.kind.clone(), e.link)).collect::<Vec<_>>();
        assert_eq!(strip(&l), strip(&local));
        assert!(remote.list(&root, &r("up")).unwrap_err().contains("outside"));
        assert!(remote.list(&root, &r("README.md")).unwrap_err().contains("not a folder"));

        let b = remote.read(&root, &r("src/lib/parse.rs"), 1000).unwrap();
        assert_eq!((b.bytes.as_slice(), b.size), (&b"pub fn parse() {}\r\nfn x() {}\r\n"[..], 30));
        assert_eq!(remote.read(&root, &r("src/main.rs"), 4).unwrap().bytes, b"fn m");
        assert_eq!(remote.read(&root, &r("it's here.txt"), 100).unwrap().bytes, b"quoted");
        assert!(remote.read(&root, &r("out.txt"), 100).unwrap_err().contains("link"));
        assert!(remote.read(&root, &r("nope.txt"), 100).unwrap_err().contains("doesn't exist"));
        assert!(remote.read("/no/such/root", &r("a"), 100).unwrap_err().contains("doesn't exist"));

        remote.write(&root, &r("src/main.rs"), b"fn main() { 1 }\n").unwrap();
        assert_eq!(std::fs::read_to_string(work.join("src/main.rs")).unwrap(), "fn main() { 1 }\n");
        assert!(remote.write(&root, &r("src/new.rs"), b"x").is_err());
        assert!(remote.write(&root, &r("out.txt"), b"x").is_err());
        assert_eq!(std::fs::read_to_string(tmp.path().join("secret.txt")).unwrap(), "outside");

        let (mut files, more) = remote.walk(&root, 100).unwrap();
        files.sort();
        assert!(!more);
        assert!(
            files.contains(&"src/lib/parse.rs".to_string()) && !files.iter().any(|f| f.starts_with("node_modules"))
        );
        let (cut, more) = remote.walk(&root, 2).unwrap();
        assert!(more && cut.len() == 2);
    }

    #[test]
    fn copies_are_named_like_a_file_manager_names_them() {
        let n = copy_names("main.rs", false);
        assert_eq!(&n[..3], ["main.rs", "main copy.rs", "main copy 2.rs"]);
        assert_eq!(&copy_names("v1.2", true)[..2], ["v1.2", "v1.2 copy"]);
        assert_eq!(&copy_names(".env", false)[..2], [".env", ".env copy"]);
    }

    #[test]
    fn pastes_files_and_folders() {
        let tmp = tree();
        let rs = local_roots(&tmp);
        let work = tmp.path().join("work");
        assert_eq!(copy(&rs, 0, "src/main.rs", 0, "src", false).unwrap(), "src/main copy.rs");
        assert_eq!(copy(&rs, 0, "src/main.rs", 0, "src", false).unwrap(), "src/main copy 2.rs");
        assert_eq!(copy(&rs, 0, "README.md", 0, "src/lib", false).unwrap(), "src/lib/README.md");
        assert_eq!(copy(&rs, 0, "src/lib", 0, "", true).unwrap(), "lib");
        assert_eq!(
            std::fs::read(work.join("lib/parse.rs")).unwrap(),
            std::fs::read(work.join("src/lib/parse.rs")).unwrap()
        );
        assert!(copy(&rs, 0, "src", 0, "src/lib", true).unwrap_err().contains("inside itself"));
        assert!(copy(&rs, 0, "src/main.rs", 0, "README.md", false).unwrap_err().contains("not a folder"));
        assert!(copy(&rs, 0, "src/main.rs", 0, "../", false).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn remote_paste_matches_the_local_one() {
        let tmp = tree();
        let work = tmp.path().join("work");
        std::os::unix::fs::symlink(tmp.path().join("secret.txt"), work.join("src/out.txt")).unwrap();
        let root = work.display().to_string();
        let remote = Remote { exec: LocalSh };
        let r = |p: &str| components(p).unwrap();
        assert_eq!(
            remote.copy(&root, &r("src/main.rs"), &root, &r("src"), &copy_names("main.rs", false)).unwrap(),
            "main copy.rs"
        );
        assert!(remote
            .copy(&root, &r("it's.md"), &root, &[], &copy_names("x", false))
            .unwrap_err()
            .contains("doesn't exist"));
        assert_eq!(remote.copy(&root, &r("src"), &root, &[], &copy_names("src", true)).unwrap(), "src copy");
        assert_eq!(
            std::fs::read_to_string(work.join("src copy/lib/parse.rs")).unwrap(),
            "pub fn parse() {}\r\nfn x() {}\r\n"
        );
        // A link inside a copied folder stays a link; it isn't followed out of the folder.
        assert!(std::fs::symlink_metadata(work.join("src copy/out.txt")).unwrap().file_type().is_symlink());
        assert!(remote
            .copy(&root, &r("src"), &root, &r("src/lib"), &copy_names("src", true))
            .unwrap_err()
            .contains("inside itself"));
        let local = Local.copy(&root, &r("src"), &root, &[], &copy_names("src", true)).unwrap();
        assert_eq!(local, "src copy 2");
        assert!(std::fs::symlink_metadata(work.join("src copy 2/out.txt")).unwrap().file_type().is_symlink());
    }

    #[test]
    fn ssh_quotes_every_argument() {
        assert_eq!(sh_quote("it's"), r"'it'\''s'");
        let c = Ssh { host: "me@box".into() }.command("echo \"$1\"", &["a b", "c'd"]);
        let args: Vec<_> = c.get_args().map(|a| a.to_string_lossy().to_string()).collect();
        let n = args.len();
        assert!(args.contains(&"BatchMode=yes".to_string()));
        assert_eq!(args[n - 3..n - 1], ["--", "me@box"]);
        assert_eq!(args[n - 1], r#"sh -c 'echo "$1"' sh 'a b' 'c'\''d'"#);
        let rs = roots(&[(Folder::Ssh { host: "me@box".into(), path: "/srv/app/".into() }, "working")]);
        assert_eq!(
            (rs[0].info.name.as_str(), rs[0].info.host.as_str(), rs[0].info.label.as_str()),
            ("app", "ssh me@box", "me@box:/srv/app/")
        );
    }

    #[test]
    fn mentions_files_and_folders() {
        let info = |id: usize, role: &str, host: &str, label: &str| RootInfo {
            id,
            name: "n".into(),
            label: label.into(),
            role: role.into(),
            host: host.into(),
        };
        let roots = [
            info(0, "working", "local", "/w"),
            info(1, "source", "local", "/src dir"),
            info(2, "source", "ssh box", "box:/srv"),
        ];
        let paths = ["/w".to_string(), "/src dir/".to_string(), "/srv".to_string()];
        let files = vec![
            vec!["README.md".to_string(), "src/main.rs".to_string(), "src/lib/parse.rs".to_string()],
            vec!["notes.md".to_string()],
            vec!["app/main.go".to_string()],
        ];
        let got = |q: &str| mentions(&roots, &paths, &files, q, 50);
        // No query: the top of each folder first, folders before files.
        let top: Vec<_> = got("").iter().map(|m| (m.root, m.path.clone())).take(5).collect();
        assert_eq!(
            top,
            [
                (0, "src/".into()),
                (0, "README.md".into()),
                (1, "notes.md".into()),
                (2, "app/".into()),
                (0, "src/lib/".into())
            ]
        );
        let m = got("parse");
        assert_eq!(
            (m[0].path.as_str(), m[0].kind.as_str(), m[0].insert.as_str()),
            ("src/lib/parse.rs", "file", "src/lib/parse.rs")
        );
        assert_eq!(
            got("main").iter().map(|m| m.insert.as_str()).collect::<Vec<_>>(),
            ["src/main.rs", "box:/srv/app/main.go"]
        );
        assert_eq!(got("notes")[0].insert, r#""/src dir/notes.md""#);
        assert_eq!(
            got("lib")[0],
            Mention { root: 0, path: "src/lib/".into(), kind: "dir".into(), insert: "src/lib/".into() }
        );
        assert!(got("zzz").is_empty());
        // Letters in a file's own name beat the same letters spread over its folders.
        let files =
            vec![vec!["ui/components/terminal/View.tsx".to_string(), "ui/components/chat/Composer.tsx".to_string()]];
        let first = mentions(&roots[..1], &paths[..1], &files, "composer", 50);
        assert_eq!(first[0].path, "ui/components/chat/Composer.tsx");
        assert_eq!(
            mentions(&roots[..1], &paths[..1], &files, "chat/comp", 50)[0].path,
            "ui/components/chat/Composer.tsx"
        );
        assert_eq!(mentions(&roots, &paths, &files, "", 2).len(), 2);
    }
}
