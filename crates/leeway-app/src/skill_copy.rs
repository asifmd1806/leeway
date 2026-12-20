//! The person's own skills (`~/.leeway/skills` on this computer) copied to each SSH host that runs their chats, so a
//! chat there finds them as a chat here does. Before a chat, a bot or a scheduled run starts or opens on a host, the
//! app asks the host's relay which of the skills it copied there it holds, and sends only those that changed here,
//! and the names to keep: one deleted here is deleted there. A skill the host has of its own under the same name is
//! left alone. Hidden files and folders, links, and skills over the size limits are not copied.

use crate::backend::Res;
use base64::Engine as _;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

/// The relay command.
pub const CMD: &str = "use_skills";
/// The host's record of the skills it holds from the app: name to hash.
const RECORD: &str = ".copied-from-app.json";
/// The most one file, and one skill, may hold to be copied.
const MAX_FILE: u64 = 5 * 1024 * 1024;
const MAX_SKILL: u64 = 20 * 1024 * 1024;
/// How deep a skill's folder is read.
const MAX_DEPTH: usize = 6;
/// How long a host may take to answer.
const WAIT: Duration = Duration::from_secs(120);

/// One of the person's skills as it is copied: its folder's name, a hash of its files, and the files.
#[derive(Clone, Debug, PartialEq)]
pub struct OwnSkill {
    pub name: String,
    pub hash: String,
    /// Path in the folder (with `/`), and the bytes.
    pub files: Vec<(String, Vec<u8>)>,
}

/// FNV-1a, 64 bits: the same on every computer and every build, so a hash made here matches the one a host kept.
fn fnv(hash: &mut u64, bytes: &[u8]) {
    for b in bytes {
        *hash ^= u64::from(*b);
        *hash = hash.wrapping_mul(0x100_0000_01b3);
    }
}

fn read_folder(base: &Path, dir: &Path, depth: usize, out: &mut Vec<(String, Vec<u8>)>, total: &mut u64) -> Res<()> {
    let mut entries: Vec<_> = std::fs::read_dir(dir).map_err(|e| e.to_string())?.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        if e.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        let ft = e.file_type().map_err(|e| e.to_string())?;
        let path = e.path();
        if ft.is_dir() {
            if depth < MAX_DEPTH {
                read_folder(base, &path, depth + 1, out, total)?;
            }
        } else if ft.is_file() {
            let len = e.metadata().map(|m| m.len()).unwrap_or(0);
            let rel = path.strip_prefix(base).unwrap_or(&path).to_string_lossy().replace('\\', "/");
            if len > MAX_FILE {
                return Err(format!("{rel} is over {} MB", MAX_FILE / (1024 * 1024)));
            }
            *total += len;
            if *total > MAX_SKILL {
                return Err(format!("it is over {} MB", MAX_SKILL / (1024 * 1024)));
            }
            out.push((rel, std::fs::read(&path).map_err(|e| e.to_string())?));
        }
    }
    Ok(())
}

/// The skills in `dir` (each folder in it with a `SKILL.md`), and why any couldn't be read.
pub fn own_skills(dir: &Path) -> (Vec<OwnSkill>, Vec<String>) {
    let (mut skills, mut problems) = (vec![], vec![]);
    let Ok(rd) = std::fs::read_dir(dir) else { return (skills, problems) };
    let mut folders: Vec<PathBuf> = rd
        .flatten()
        .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .map(|e| e.path())
        .filter(|p| p.join("SKILL.md").is_file())
        .collect();
    folders.sort();
    for folder in folders {
        let name = folder.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let mut files = vec![];
        if let Err(e) = read_folder(&folder, &folder, 1, &mut files, &mut 0) {
            problems.push(format!("skill {name} wasn't copied: {e}"));
            continue;
        }
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        for (path, data) in &files {
            fnv(&mut h, path.as_bytes());
            fnv(&mut h, &[0]);
            fnv(&mut h, &(data.len() as u64).to_le_bytes());
            fnv(&mut h, data);
        }
        skills.push(OwnSkill { name, hash: format!("{h:016x}"), files });
    }
    (skills, problems)
}

/// Bring the host's copies of the person's skills in step with `skills`, through `call` (the relay's). Returns what
/// couldn't be done.
pub fn sync_with(call: impl Fn(&str, Value) -> Res<Value>, skills: &[OwnSkill]) -> Vec<String> {
    let held = match call(CMD, json!({"action": "state"})) {
        Ok(v) => v,
        // A host from before skills were copied doesn't know the command: nothing to do there.
        Err(e) if e.contains("unknown command") => return vec![],
        Err(e) => return vec![format!("skills: {e}")],
    };
    let held: BTreeMap<String, String> = serde_json::from_value(held["skills"].clone()).unwrap_or_default();
    let changed: Vec<Value> = skills
        .iter()
        .filter(|s| held.get(&s.name) != Some(&s.hash))
        .map(|s| {
            let files: Vec<Value> = s
                .files
                .iter()
                .map(|(p, d)| json!({"path": p, "data": base64::engine::general_purpose::STANDARD.encode(d)}))
                .collect();
            json!({"name": s.name, "hash": s.hash, "files": files})
        })
        .collect();
    let keep: Vec<&str> = skills.iter().map(|s| s.name.as_str()).collect();
    if changed.is_empty() && held.keys().all(|n| keep.contains(&n.as_str())) {
        return vec![];
    }
    match call(CMD, json!({"action": "put", "skills": changed, "keep": keep})) {
        Ok(v) => v["problems"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(|p| format!("skills: {p}"))
            .collect(),
        Err(e) => vec![format!("skills: {e}")],
    }
}

/// Bring host `relay`'s copies of this computer's skills in step with them.
pub fn sync(relay: &crate::remote::Relay) -> Vec<String> {
    let (skills, mut problems) = own_skills(&leeway_core::config::home().join("skills"));
    problems.extend(sync_with(|cmd, args| relay.call(cmd, args, WAIT), &skills));
    problems
}

/// A single plain folder or file name: no `..`, no root, no separators of its own.
fn plain_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && matches!(Path::new(name).components().collect::<Vec<_>>()[..], [Component::Normal(_)])
}

/// A path inside a skill's folder.
fn inside(path: &str) -> bool {
    !path.is_empty() && Path::new(path).components().all(|c| matches!(c, Component::Normal(_)))
}

fn read_record(dir: &Path) -> BTreeMap<String, String> {
    std::fs::read(dir.join(RECORD)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn write_record(dir: &Path, record: &BTreeMap<String, String>) -> Res<()> {
    let tmp = dir.join(format!("{RECORD}.tmp"));
    std::fs::write(&tmp, serde_json::to_vec_pretty(record).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, dir.join(RECORD)).map_err(|e| e.to_string())
}

/// Write one copied skill into `dir`, through a folder beside it, so a chat never reads half of it.
fn put_one(dir: &Path, staging: &Path, s: &Value) -> Res<(String, String)> {
    let name = s["name"].as_str().unwrap_or("");
    let hash = s["hash"].as_str().unwrap_or("");
    if !plain_name(name) || hash.is_empty() {
        return Err(format!("{name:?} isn't a skill folder name"));
    }
    let tmp = staging.join(name);
    let _ = std::fs::remove_dir_all(&tmp);
    for f in s["files"].as_array().into_iter().flatten() {
        let path = f["path"].as_str().unwrap_or("");
        if !inside(path) {
            let _ = std::fs::remove_dir_all(&tmp);
            return Err(format!("{name}: {path:?} isn't a path in its folder"));
        }
        let data = base64::engine::general_purpose::STANDARD
            .decode(f["data"].as_str().unwrap_or(""))
            .map_err(|e| format!("{name}: {path}: {e}"))?;
        let to = tmp.join(path);
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{name}: {e}"))?;
        }
        std::fs::write(&to, data).map_err(|e| format!("{name}: {path}: {e}"))?;
    }
    if !tmp.join("SKILL.md").is_file() {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(format!("{name} has no SKILL.md"));
    }
    let to = dir.join(name);
    if to.exists() {
        std::fs::remove_dir_all(&to).map_err(|e| format!("{name}: {e}"))?;
    }
    std::fs::rename(&tmp, &to).map_err(|e| format!("{name}: {e}"))?;
    Ok((name.to_string(), hash.to_string()))
}

/// The relay's side of [`CMD`] with skills folder `dir` (`~/.leeway/skills` on the host): `state` answers the skills
/// it holds from the app, by name and hash; `put` writes `skills` and deletes the ones it holds from the app that
/// aren't in `keep`. A skill of the host's own is never touched.
pub fn serve_in(dir: &Path, args: &Value) -> Res<Value> {
    let mut record = read_record(dir);
    match args["action"].as_str().unwrap_or("") {
        "state" => Ok(json!({ "skills": record })),
        "put" => {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            let staging = dir.with_file_name("skills-incoming");
            std::fs::create_dir_all(&staging).map_err(|e| e.to_string())?;
            let mut problems: Vec<String> = vec![];
            for s in args["skills"].as_array().into_iter().flatten() {
                let name = s["name"].as_str().unwrap_or("");
                if dir.join(name).exists() && !record.contains_key(name) {
                    problems.push(format!("{name}: the host has a skill of its own with that name, so it was kept"));
                    continue;
                }
                match put_one(dir, &staging, s) {
                    Ok((name, hash)) => {
                        record.insert(name, hash);
                    }
                    Err(e) => problems.push(e),
                }
            }
            let keep: Vec<&str> = args["keep"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            let gone: Vec<String> = record.keys().filter(|n| !keep.contains(&n.as_str())).cloned().collect();
            for name in gone {
                if plain_name(&name) {
                    let path = dir.join(&name);
                    if path.exists() {
                        if let Err(e) = std::fs::remove_dir_all(&path) {
                            problems.push(format!("{name}: {e}"));
                            continue;
                        }
                    }
                }
                record.remove(&name);
            }
            let _ = std::fs::remove_dir(&staging);
            write_record(dir, &record)?;
            Ok(json!({ "problems": problems }))
        }
        other => Err(format!("{CMD}: no action {other:?}")),
    }
}

/// The relay's side of [`CMD`], on the host's own skills folder.
pub fn serve(args: &Value) -> Res<Value> {
    serve_in(&leeway_core::config::home().join("skills"), args)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    fn write(dir: &Path, rel: &str, text: &str) {
        let p = dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    #[test]
    fn skills_are_copied_kept_in_step_and_the_hosts_own_left_alone() {
        let here = tempfile::tempdir().unwrap();
        let there = tempfile::tempdir().unwrap();
        let (mine, theirs) = (here.path().join("skills"), there.path().join("skills"));
        write(&mine, "pdf/SKILL.md", "---\nname: pdf\n---\nFill.");
        write(&mine, "pdf/scripts/fill.py", "print(1)");
        write(&mine, "pdf/.git/HEAD", "x");
        write(&mine, "notes/SKILL.md", "Notes.");
        write(&mine, "not-a-skill/readme.md", "x");
        write(&theirs, "notes/SKILL.md", "The host's own.");

        let calls = RefCell::new(0);
        let call = |cmd: &str, args: Value| {
            assert_eq!(cmd, CMD);
            *calls.borrow_mut() += 1;
            serve_in(&theirs, &args)
        };
        let (skills, problems) = own_skills(&mine);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(skills.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["notes", "pdf"]);
        let problems = sync_with(call, &skills);
        assert_eq!(std::fs::read_to_string(theirs.join("pdf/scripts/fill.py")).unwrap(), "print(1)");
        assert!(!theirs.join("pdf/.git").exists());
        assert_eq!(std::fs::read_to_string(theirs.join("notes/SKILL.md")).unwrap(), "The host's own.");
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].contains("notes") && problems[0].contains("its own"), "{problems:?}");
        assert!(!there.path().join("skills-incoming").exists());

        // Nothing changed: only the state is asked for (the host's own `notes` is still not ours to write).
        *calls.borrow_mut() = 0;
        let (skills, _) = own_skills(&mine);
        let call = |_: &str, args: Value| {
            *calls.borrow_mut() += 1;
            serve_in(&theirs, &args)
        };
        sync_with(call, &skills[1..]);
        assert_eq!(*calls.borrow(), 1);

        // A change here is copied; a skill deleted here goes there too.
        write(&mine, "pdf/SKILL.md", "---\nname: pdf\n---\nFill it.");
        let (skills, _) = own_skills(&mine);
        sync_with(|_, a| serve_in(&theirs, &a), &skills);
        assert!(std::fs::read_to_string(theirs.join("pdf/SKILL.md")).unwrap().ends_with("Fill it."));
        std::fs::remove_dir_all(mine.join("pdf")).unwrap();
        let (skills, _) = own_skills(&mine);
        sync_with(|_, a| serve_in(&theirs, &a), &skills);
        assert!(!theirs.join("pdf").exists());
        assert!(theirs.join("notes/SKILL.md").exists(), "the host's own skill stays");
        assert!(read_record(&theirs).is_empty());
    }

    #[test]
    fn the_host_refuses_names_and_paths_outside_its_skills_folder() {
        let there = tempfile::tempdir().unwrap();
        let dir = there.path().join("skills");
        let data = base64::engine::general_purpose::STANDARD.encode("x");
        for (name, path) in
            [("..", "SKILL.md"), ("a/b", "SKILL.md"), ("ok", "../escape"), ("ok2", "/etc/x"), (".hidden", "SKILL.md")]
        {
            let r = serve_in(
                &dir,
                &json!({"action": "put", "keep": [name],
                "skills": [{"name": name, "hash": "1", "files": [{"path": path, "data": data}]}]}),
            )
            .unwrap();
            assert_eq!(r["problems"].as_array().unwrap().len(), 1, "{name} {path}: {r}");
        }
        assert!(!there.path().join("escape").exists());
        assert!(read_record(&dir).is_empty());
        assert!(serve_in(&dir, &json!({"action": "nope"})).is_err());
    }

    #[test]
    fn a_host_without_the_command_is_no_problem() {
        let skills = vec![OwnSkill { name: "a".into(), hash: "1".into(), files: vec![] }];
        assert!(sync_with(|_, _| Err("unknown command use_skills".into()), &skills).is_empty());
        assert_eq!(sync_with(|_, _| Err("closed".into()), &skills), ["skills: closed"]);
    }
}
