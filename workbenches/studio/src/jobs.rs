//! Media jobs: what a chat asked a provider to make. Pictures and sound mostly come back at once; video is a job the
//! provider works on for minutes, which Leeway follows in the background while the chat carries on.
//!
//! A session keeps its jobs in `.state/jobs.json`, so they outlast a restart: the chat follows its open jobs again
//! when it next starts or the person next writes, wherever the chat runs (on an SSH host, the host follows them).
//! When a job finishes, its files are saved to the project's `media/images`, `media/video` or `media/sound` folder
//! and kept as the chat's artifacts, and the chat finds a note about it in its inbox with its next model call.

use leeway_core::config::Config;
use leeway_studio::media::{self as m, Ask, Handle, Kind, Started, Use};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// A job that is still being made.
pub const RUNNING: &str = "running";
pub const DONE: &str = "done";
pub const FAILED: &str = "failed";
pub const STOPPED: &str = "stopped";

/// One thing a chat asked for.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Job {
    /// Its id in the chat, such as `j3f9a2c`.
    pub id: String,
    /// What it makes, as a kind's id (`text_to_video`).
    pub kind: String,
    pub provider: String,
    pub model: String,
    pub prompt: String,
    /// Record the input paths and their roles for later correction, not the actual image bytes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub video_refs: Option<m::VideoReferences>,
    /// The name its files get, without their extension.
    pub name: String,
    /// `running`, `done`, `failed` or `stopped`.
    pub status: String,
    /// How the provider knows the job, while it is being made.
    pub handle: Handle,
    /// The files it made, as full paths.
    pub files: Vec<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub error: String,
    pub started: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finished: Option<f64>,
}

impl Job {
    pub fn kind(&self) -> Option<Kind> {
        Kind::from_id(&self.kind)
    }

    pub fn running(&self) -> bool {
        self.status == RUNNING
    }

    /// One line for the model: id, what, status, model, files or error.
    pub fn line(&self, now: f64) -> String {
        let what = self.kind().map_or_else(|| self.kind.clone(), |k| k.label().to_lowercase());
        let prompt: String = self.prompt.chars().take(60).collect();
        let head = format!("{} {what} \"{prompt}\" with {} ({})", self.id, self.provider, self.model);
        let mut line = match self.status.as_str() {
            RUNNING => format!("{head}: running for {}", ago(now - self.started)),
            DONE => format!("{head}: done\n  {}", self.files.join("\n  ")),
            other => format!(
                "{head}: {other}{}",
                if self.error.is_empty() { String::new() } else { format!(": {}", self.error) }
            ),
        };
        if let Some(refs) = &self.video_refs {
            if let Ok(details) = serde_json::to_string(refs) {
                line.push_str(&format!("\n  video references: {details}"));
            }
        }
        line
    }
}

fn ago(s: f64) -> String {
    let s = s.max(0.0) as u64;
    if s < 90 {
        format!("{s} s")
    } else {
        format!("{} min", s / 60)
    }
}

fn now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

/// Where a chat's jobs run and land: its session folder, its working folder (the project), and how its artifacts are
/// kept.
#[derive(Clone, Debug)]
pub struct Place {
    pub session_dir: PathBuf,
    pub workdir: PathBuf,
    pub session_id: String,
    /// Keep finished files as artifacts (the person's Artifacts setting).
    pub artifacts: bool,
    pub copy_max: u64,
}

impl Place {
    pub fn new(session_dir: &Path, workdir: &Path, config: &Config) -> Place {
        Place {
            session_dir: session_dir.to_path_buf(),
            workdir: workdir.to_path_buf(),
            session_id: session_dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            artifacts: config.artifacts,
            copy_max: leeway_core::artifact::copy_max(config),
        }
    }
}

fn path(session_dir: &Path) -> PathBuf {
    session_dir.join(".state").join("jobs.json")
}

/// Held while the jobs file is changed, so the chat and the jobs it follows don't overwrite each other.
fn lock(session_dir: &Path) -> Option<std::fs::File> {
    let dir = session_dir.join(".state");
    std::fs::create_dir_all(&dir).ok()?;
    let f = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(dir.join("jobs.lock")).ok()?;
    f.lock().ok()?;
    Some(f)
}

/// The chat's jobs, oldest first.
pub fn load(session_dir: &Path) -> Vec<Job> {
    std::fs::read(path(session_dir)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn change<T>(session_dir: &Path, f: impl FnOnce(&mut Vec<Job>) -> T) -> Result<T, String> {
    let _held = lock(session_dir);
    let mut jobs = load(session_dir);
    let out = f(&mut jobs);
    let p = path(session_dir);
    let tmp = p.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(&jobs).map_err(|e| e.to_string())?)
        .map_err(|e| format!("saving the media jobs: {e}"))?;
    std::fs::rename(&tmp, &p).map_err(|e| format!("saving the media jobs: {e}"))?;
    Ok(out)
}

fn new_id() -> String {
    let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    format!("j{:06x}", (n / 1000) as u64 & 0xff_ffff)
}

/// Ask `u` (provider `provider`'s) for `kind` as `ask` says, as a job of the chat at `place` whose files are named `name`. Files that come
/// back at once are saved now; a job the provider works on is followed in the background.
pub fn start(
    place: &Place,
    config: &Config,
    kind: Kind,
    provider: &str,
    u: &Use,
    ask: &Ask,
    name: &str,
) -> Result<Job, String> {
    let started = m::start(u, kind, ask)?;
    let mut job = Job {
        id: new_id(),
        kind: kind.id().into(),
        provider: provider.into(),
        model: u.model.clone(),
        prompt: ask.prompt.clone(),
        video_refs: ask.video_refs.clone(),
        name: name.into(),
        status: RUNNING.into(),
        started: now(),
        ..Job::default()
    };
    while load(&place.session_dir).iter().any(|j| j.id == job.id) {
        job.id = new_id();
    }
    match started {
        Started::Done(made) => {
            job.files = save(place, kind, &job, made)?;
            job.status = DONE.into();
            job.finished = Some(now());
        }
        Started::Job(h) => job.handle = h,
    }
    let kept = job.clone();
    change(&place.session_dir, |jobs| jobs.push(kept))?;
    if job.running() {
        follow(place, config, &job.id);
    }
    Ok(job)
}

/// Write `made` into the project's media folder for `kind`, named after `job`, and keep each file as an artifact
/// with the provider, model and prompt it was made with.
fn save(place: &Place, kind: Kind, job: &Job, made: Vec<m::Made>) -> Result<Vec<String>, String> {
    let (stem, prompt) = (job.name.as_str(), job.prompt.as_str());
    let dir = place.workdir.join("media").join(kind.folder());
    std::fs::create_dir_all(&dir).map_err(|e| format!("making {}: {e}", dir.display()))?;
    let mut wrote = vec![];
    for file in made {
        let mut p = dir.join(format!("{stem}.{}", file.ext));
        let mut n = 2;
        while p.exists() {
            p = dir.join(format!("{stem}-{n}.{}", file.ext));
            n += 1;
        }
        std::fs::write(&p, &file.bytes).map_err(|e| format!("writing {}: {e}", p.display()))?;
        if place.artifacts {
            let opts = leeway_core::artifact::Add {
                title: Some(prompt.chars().take(80).collect()),
                kind: None,
                how: leeway_core::artifact::How::Auto,
                made_by: leeway_core::artifact::MadeBy { session: place.session_id.clone(), thread_of: None },
                turn: 0,
                copy_max: place.copy_max,
            };
            if let Ok((a, _)) = leeway_core::artifact::add(&place.session_dir, &p, &opts) {
                let with = leeway_core::artifact::MadeWith {
                    provider: job.provider.clone(),
                    model: job.model.clone(),
                    prompt: prompt.into(),
                };
                let _ = leeway_core::artifact::describe(&place.session_dir, &a.id, with);
            }
        }
        wrote.push(p.display().to_string());
    }
    Ok(wrote)
}

/// The jobs being followed in this program, as `session folder|job id`, so each is followed once.
fn followed() -> &'static Mutex<HashSet<String>> {
    static ONE: std::sync::OnceLock<Mutex<HashSet<String>>> = std::sync::OnceLock::new();
    ONE.get_or_init(|| Mutex::new(HashSet::new()))
}

/// How long to wait between looks at a job, and the longest a job is followed.
#[cfg(not(test))]
const PAUSES: (u64, u64, u64) = (3_000, 15_000, 6 * 3_600_000);
#[cfg(test)]
const PAUSES: (u64, u64, u64) = (5, 20, 5_000);

/// Follow the job `id` of the chat at `place` in the background until it is done, fails or is stopped. A job that
/// is already followed in this program isn't followed twice.
pub fn follow(place: &Place, config: &Config, id: &str) {
    let key = format!("{}|{id}", place.session_dir.display());
    if !followed().lock().map(|mut f| f.insert(key.clone())).unwrap_or(false) {
        return;
    }
    let (place, config, id) = (place.clone(), config.clone(), id.to_string());
    std::thread::spawn(move || {
        follow_now(&place, &config, &id);
        if let Ok(mut f) = followed().lock() {
            f.remove(&key);
        }
    });
}

fn follow_now(place: &Place, config: &Config, id: &str) {
    let (first, most, longest) = PAUSES;
    let begun = Instant::now();
    let mut pause = first;
    let mut misses = 0;
    loop {
        let Some(job) = load(&place.session_dir).into_iter().find(|j| j.id == id) else { return };
        if !job.running() {
            return;
        }
        let Some(kind) = job.kind() else {
            return finish(place, id, FAILED, vec![], "it names nothing Studio makes".into());
        };
        let u = match m::endpoint(config, &job.provider) {
            Ok(endpoint) => Use { endpoint, model: job.model.clone(), voice: String::new() },
            Err(e) => return finish(place, id, FAILED, vec![], e),
        };
        match m::check(&u, kind, &job.handle) {
            Ok(Some(made)) => {
                return match save(place, kind, &job, made) {
                    Ok(files) => finish(place, id, DONE, files, String::new()),
                    Err(e) => finish(place, id, FAILED, vec![], e),
                };
            }
            Ok(None) => misses = 0,
            // The provider said it couldn't make it; anything else (the network, a busy service) is tried again.
            Err(e) if e.contains("couldn't make it") || e.contains("made no") || misses >= 5 => {
                return finish(place, id, FAILED, vec![], e)
            }
            Err(_) => misses += 1,
        }
        if begun.elapsed() > Duration::from_millis(longest) {
            return finish(
                place,
                id,
                FAILED,
                vec![],
                format!(
                    "it hadn't finished after {} hours; it may still finish on the provider's site",
                    longest / 3_600_000
                ),
            );
        }
        std::thread::sleep(Duration::from_millis(pause));
        pause = (pause * 3 / 2).min(most);
    }
}

/// Mark the job finished and leave the chat a note about it.
fn finish(place: &Place, id: &str, status: &str, files: Vec<String>, error: String) {
    let job = change(&place.session_dir, |jobs| {
        let j = jobs.iter_mut().find(|j| j.id == id)?;
        if !j.running() {
            return None;
        }
        j.status = status.into();
        j.files = files;
        j.error = error;
        j.finished = Some(now());
        Some(j.clone())
    });
    let Ok(Some(job)) = job else { return };
    if let Ok(mut done) = finished().lock() {
        done.push((place.session_id.clone(), job.clone()));
        let over = done.len().saturating_sub(FINISHED_KEPT);
        done.drain(..over);
    }
    let text = match job.status.as_str() {
        DONE => format!("media job {} finished: {}", job.id, job.files.join(", ")),
        _ => format!("media job {} {}: {}", job.id, job.status, job.error),
    };
    let what = job.kind().map_or_else(|| job.kind.clone(), |k| k.label().to_string());
    let _ = leeway_core::thread::deliver(
        &place.session_dir,
        &leeway_core::thread::Delivery {
            t: now(),
            thread: job.id.clone(),
            title: what,
            kind: "media".into(),
            state: job.status.clone(),
            text,
        },
    );
}

/// How many finished jobs [`finished_since`] remembers.
const FINISHED_KEPT: usize = 50;

/// The jobs this program saw finish, with their chat's session id, oldest first.
fn finished() -> &'static Mutex<Vec<(String, Job)>> {
    static ONE: std::sync::OnceLock<Mutex<Vec<(String, Job)>>> = std::sync::OnceLock::new();
    ONE.get_or_init(|| Mutex::new(Vec::new()))
}

/// The jobs this program followed that finished after `since` (seconds since 1970), each with its chat's session
/// id, so the window can say a video is ready wherever the person is.
pub fn finished_since(since: f64) -> Vec<(String, Job)> {
    finished()
        .lock()
        .map(|d| d.iter().filter(|(_, j)| j.finished.unwrap_or(0.0) > since).cloned().collect())
        .unwrap_or_default()
}

/// Seconds since 1970, by this program's clock.
pub fn clock() -> f64 {
    now()
}

/// Follow again every job of the chat at `place` that was being made when it last stopped.
pub fn resume(place: &Place, config: &Config) {
    for j in load(&place.session_dir).into_iter().filter(Job::running) {
        follow(place, config, &j.id);
    }
}

/// Wait until the jobs `ids` (every running job when empty) are no longer running, `seconds` pass or `cancel` is set,
/// and answer the jobs as they are then.
pub fn wait(session_dir: &Path, ids: &[String], seconds: f64, cancel: &AtomicBool) -> Vec<Job> {
    let ids: Vec<String> = if ids.is_empty() {
        load(session_dir).into_iter().filter(Job::running).map(|j| j.id).collect()
    } else {
        ids.to_vec()
    };
    let until = Instant::now() + Duration::from_secs_f64(seconds.max(0.0));
    loop {
        let jobs: Vec<Job> = load(session_dir).into_iter().filter(|j| ids.contains(&j.id)).collect();
        if jobs.iter().all(|j| !j.running()) || Instant::now() >= until || cancel.load(Ordering::SeqCst) {
            return jobs;
        }
        std::thread::sleep(Duration::from_millis(if cfg!(test) { 10 } else { 500 }));
    }
}

/// Stop the job `id`, where its provider can. Answers the job as it is then.
pub fn stop(session_dir: &Path, config: &Config, id: &str) -> Result<Job, String> {
    let job =
        load(session_dir).into_iter().find(|j| j.id == id).ok_or_else(|| format!("there is no media job {id}"))?;
    if !job.running() {
        return Ok(job);
    }
    let endpoint = m::endpoint(config, &job.provider)?;
    m::stop(&Use { endpoint, model: job.model.clone(), voice: String::new() }, &job.handle)?;
    change(session_dir, |jobs| {
        let j = jobs.iter_mut().find(|j| j.id == id)?;
        if j.running() {
            j.status = STOPPED.into();
            j.finished = Some(now());
        }
        Some(j.clone())
    })?
    .ok_or_else(|| format!("there is no media job {id}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_finished_job_is_saved_and_noted() {
        let dir = tempfile::tempdir().unwrap();
        let session = dir.path().join("s1");
        let work = dir.path().join("work");
        std::fs::create_dir_all(session.join(".state")).unwrap();
        let place = Place {
            session_dir: session.clone(),
            workdir: work.clone(),
            session_id: "s1".into(),
            artifacts: true,
            copy_max: 1 << 20,
        };
        let job = Job {
            id: "j1".into(),
            kind: "text_to_video".into(),
            provider: "fal".into(),
            model: "x".into(),
            prompt: "A kite".into(),
            name: "kite".into(),
            status: RUNNING.into(),
            ..Job::default()
        };
        change(&session, |jobs| jobs.push(job.clone())).unwrap();
        let files =
            save(&place, Kind::TextToVideo, &job, vec![m::Made { bytes: b"mp4".to_vec(), ext: "mp4".into() }]).unwrap();
        finish(&place, "j1", DONE, files.clone(), String::new());
        assert!(files[0].ends_with("media/video/kite.mp4") && std::fs::read(&files[0]).unwrap() == b"mp4");
        let job = &load(&session)[0];
        assert_eq!((job.status.as_str(), job.files.clone()), (DONE, files.clone()));
        // The file is kept as an artifact that says what made it, and the window can hear that it finished.
        let kept = leeway_core::artifact::Index::load(&session).artifacts;
        let with = kept[0].made_with.clone().unwrap();
        assert_eq!((with.provider.as_str(), with.model.as_str(), with.prompt.as_str()), ("fal", "x", "A kite"));
        assert!(finished_since(0.0).iter().any(|(s, j)| s == "s1" && j.id == "j1" && j.status == DONE));
        // A second finish changes nothing and leaves no second note.
        finish(&place, "j1", FAILED, vec![], "late".into());
        assert_eq!(load(&session)[0].status, DONE);
        let notes = leeway_core::thread::take_inbox(&session);
        assert_eq!(notes.len(), 1);
        assert!(notes[0].kind == "media" && notes[0].text.contains("media job j1 finished") && !notes[0].wakes());
        // Waiting on finished jobs answers at once.
        assert_eq!(wait(&session, &["j1".into()], 5.0, &AtomicBool::new(false))[0].status, DONE);
        assert!(load(&session)[0].line(now()).contains("kite.mp4"));
    }

    /// A server that answers each request with the next of `replies` (JSON, where `{base}` becomes its address).
    fn serve(replies: Vec<serde_json::Value>) -> String {
        use std::io::{BufRead, BufReader, Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let own = base.clone();
        std::thread::spawn(move || {
            for reply in replies {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut length = 0usize;
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if line.to_ascii_lowercase().starts_with("content-length:") {
                        length = line[15..].trim().parse().unwrap();
                    }
                    if line == "\r\n" {
                        break;
                    }
                }
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                let out = reply.to_string().replace("{base}", &own);
                write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{out}", out.len()).unwrap();
            }
        });
        base
    }

    #[test]
    fn a_video_job_is_followed_in_the_background_until_its_file_is_saved() {
        let dir = tempfile::tempdir().unwrap();
        let base = serve(vec![
            serde_json::json!({"request_id": "r1", "status_url": "{base}/status", "response_url": "{base}/result", "cancel_url": "{base}/cancel"}),
            serde_json::json!({"status": "IN_QUEUE"}),
            serde_json::json!({"status": "COMPLETED"}),
            serde_json::json!({"video": {"url": "data:video/mp4;base64,TVA0"}}),
        ]);
        let mut config = Config::default();
        config.providers.insert(
            "my-fal".into(),
            serde_json::json!({"type": "fal", "api_base": base, "api_key_env": "MY_FAL_JOB_KEY", "list_models": false}),
        );
        leeway_providers::http::set_api_key("MY_FAL_JOB_KEY", Some("k".into()));
        let session = dir.path().join("s2");
        std::fs::create_dir_all(session.join(".state")).unwrap();
        let place = Place {
            session_dir: session.clone(),
            workdir: dir.path().join("work"),
            session_id: "s2".into(),
            artifacts: false,
            copy_max: 0,
        };
        let u = Use {
            endpoint: m::endpoint(&config, "my-fal").unwrap(),
            model: "fal-ai/some-video".into(),
            voice: String::new(),
        };
        let ask = Ask { prompt: "A kite".into(), ..Ask::default() };
        let job = start(&place, &config, Kind::TextToVideo, "my-fal", &u, &ask, "kite").unwrap();
        assert!(job.running() && job.handle.stop.ends_with("/cancel"), "{job:?}");
        let done = wait(&session, std::slice::from_ref(&job.id), 5.0, &AtomicBool::new(false));
        assert_eq!(done[0].status, DONE, "{done:?}");
        assert_eq!(std::fs::read(dir.path().join("work/media/video/kite.mp4")).unwrap(), b"MP4");
        assert!(leeway_core::thread::take_inbox(&session)[0].text.contains(&format!("media job {} finished", job.id)));
        leeway_providers::http::set_api_key("MY_FAL_JOB_KEY", None);
    }
}
