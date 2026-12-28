//! Common supervision and file-backed I/O for command tools.
//!
//! Callers still choose the sandbox, environment, process-group setup, output file
//! and retention policy. Only the mechanics of waiting, interrupting and reading
//! a bounded snapshot are shared.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::process::{Child, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Interruption {
    Cancelled,
    TimedOut,
}

pub(crate) struct Completion {
    pub status: Option<ExitStatus>,
    pub interruption: Option<Interruption>,
}

/// A finite input stream must not block supervision if the child never reads stdin.
/// An anonymous (or delete-on-close on Windows) temporary file also needs no helper
/// thread and delivers EOF after exactly the provided bytes. The file uses tempfile's restrictive creation and automatic deletion, so neither
/// the payload nor a pathname needs to be retained after the child closes stdin.
pub(crate) fn finite_stdin(input: &[u8]) -> io::Result<Stdio> {
    let mut file = tempfile::tempfile()?;
    file.write_all(input)?;
    file.rewind()?;
    Ok(Stdio::from(file))
}

/// Wait for a child that the caller has placed in its own Unix process group or
/// Windows process tree. Check exit first, then cancellation, then the deadline.
/// A direct kill is a fallback if signalling the group/tree did not stop the child.
pub(crate) fn supervise(child: &mut Child, deadline: Instant, cancel: &AtomicBool) -> io::Result<Completion> {
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Completion { status: Some(status), interruption: None });
        }
        let interruption = if cancel.load(Ordering::SeqCst) {
            Some(Interruption::Cancelled)
        } else if Instant::now() >= deadline {
            Some(Interruption::TimedOut)
        } else {
            None
        };
        if interruption.is_some() {
            kill_group(child.id() as i32);
            let _ = child.kill();
            return Ok(Completion { status: child.wait().ok(), interruption });
        }
        // A short poll interval keeps cancellation responsive without a busy loop.
        std::thread::sleep(Duration::from_millis(15).min(deadline.saturating_duration_since(Instant::now())));
    }
}

#[cfg(unix)]
pub fn kill_group(pid: i32) {
    // SAFETY: kill(2) with a negative pid signals the process group the child leads; it has no memory effects.
    unsafe {
        libc::kill(-pid, libc::SIGKILL);
    }
}

/// Windows has no process groups to signal; taskkill /T ends the shell and every process it started.
#[cfg(windows)]
pub fn kill_group(pid: i32) {
    let _ = std::process::Command::new("taskkill")
        .args(["/T", "/F", "/PID", &pid.to_string()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

pub(crate) enum Retention {
    /// The plugin protocol retains the first bytes only.
    Head(u64),
    /// Bash keeps the head and tail with an omitted-byte marker for the middle.
    HeadTail(u64),
}

/// Read at most the selected byte limit (plus the omission marker if applicable).
/// Snapshot file size once; a background descendant may still be appending to the
/// file after its parent exits, so read_to_end alone is not a bounded capture.
pub(crate) fn capture(file: &mut File, retention: Retention) -> io::Result<Vec<u8>> {
    file.rewind()?;
    let mut raw = Vec::new();
    let size = file.metadata()?.len();
    match retention {
        Retention::Head(limit) => {
            (&mut *file).take(size.min(limit)).read_to_end(&mut raw)?;
        }
        Retention::HeadTail(limit) => {
            if size <= limit {
                (&mut *file).take(size).read_to_end(&mut raw)?;
            } else {
                let head = limit / 2;
                let tail = limit - head;
                (&mut *file).take(head).read_to_end(&mut raw)?;
                raw.extend(format!("\n…[{} bytes omitted here]…\n", size - limit).into_bytes());
                file.seek(SeekFrom::Start(size - tail))?;
                (&mut *file).take(tail).read_to_end(&mut raw)?;
            }
        }
    }
    Ok(raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retains_head_or_head_and_tail_without_changing_the_log() {
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(b"abcdefghijklmnopqrst").unwrap();
        assert_eq!(capture(&mut file, Retention::Head(9)).unwrap(), b"abcdefghi");
        assert_eq!(
            capture(&mut file, Retention::HeadTail(9)).unwrap(),
            "abcd\n…[11 bytes omitted here]…\npqrst".as_bytes()
        );
        assert_eq!(capture(&mut file, Retention::HeadTail(20)).unwrap(), b"abcdefghijklmnopqrst");
        assert_eq!(file.metadata().unwrap().len(), 20);
    }

    // Run in a separate copy of the test executable. This exercises actual
    // inherited stdin handles on Windows as well as Unix without external tools.
    #[test]
    #[ignore = "helper invoked by finite_input_delivers_exact_bytes_and_eof"]
    fn echo_stdin_in_child() {
        // A developer running the ignored tests manually must never read their
        // terminal stdin or write a file in the source checkout.
        if std::env::var("LEEWAY_PROCESS_TEST_CHILD").as_deref() != Ok("1") {
            return;
        }
        let mut bytes = Vec::new();
        io::stdin().read_to_end(&mut bytes).unwrap();
        std::fs::write("stdin-received.bin", bytes).unwrap();
    }

    #[test]
    fn finite_input_delivers_exact_bytes_and_eof() {
        let dir = tempfile::tempdir().unwrap();
        let bytes = [b"a\0\r\n".as_slice(), "é".as_bytes(), &vec![b'x'; 96 * 1024]].concat();
        let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
        cmd.args(["--exact", "process::tests::echo_stdin_in_child", "--ignored"])
            .current_dir(dir.path())
            .env("LEEWAY_PROCESS_TEST_CHILD", "1")
            .stdin(finite_stdin(&bytes).unwrap())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }
        let mut child = cmd.spawn().unwrap();
        let outcome = supervise(&mut child, Instant::now() + Duration::from_secs(10), &AtomicBool::new(false)).unwrap();
        assert_eq!(outcome.interruption, None);
        assert!(outcome.status.unwrap().success());
        assert_eq!(std::fs::read(dir.path().join("stdin-received.bin")).unwrap(), bytes);
    }

    #[test]
    fn handles_empty_capture() {
        let mut file = tempfile::tempfile().unwrap();
        assert!(capture(&mut file, Retention::Head(1)).unwrap().is_empty());
        assert!(capture(&mut file, Retention::HeadTail(1)).unwrap().is_empty());
    }
}
