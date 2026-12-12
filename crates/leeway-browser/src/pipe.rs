//! CDP over a pipe: Chrome started with `--remote-debugging-pipe` reads commands from its file descriptor 3 and
//! writes answers and events to 4, each message ending with a NUL byte. Only the program that started Chrome holds
//! the other ends, so nothing else on the computer can drive this Chrome (unlike a debugging port).

use std::io::{self, BufRead, BufReader, Read, Write};

/// Writes messages to Chrome's fd 3.
pub struct PipeSender<W: Write + Send> {
    w: W,
}

impl<W: Write + Send> PipeSender<W> {
    pub fn new(w: W) -> Self {
        PipeSender { w }
    }
}

impl<W: Write + Send> crate::cdp::Sender for PipeSender<W> {
    fn send(&mut self, message: &str) -> io::Result<()> {
        self.w.write_all(message.as_bytes())?;
        self.w.write_all(&[0])?;
        self.w.flush()
    }
}

/// Reads messages from Chrome's fd 4.
pub struct PipeReceiver<R: Read + Send> {
    r: BufReader<R>,
}

impl<R: Read + Send> PipeReceiver<R> {
    pub fn new(r: R) -> Self {
        PipeReceiver { r: BufReader::with_capacity(1 << 20, r) }
    }
}

impl<R: Read + Send> crate::cdp::Receiver for PipeReceiver<R> {
    fn recv(&mut self) -> io::Result<Option<String>> {
        let mut buf = Vec::new();
        let n = self.r.read_until(0, &mut buf)?;
        if n == 0 {
            return Ok(None);
        }
        if buf.last() == Some(&0) {
            buf.pop();
        }
        Ok(Some(String::from_utf8_lossy(&buf).into_owned()))
    }
}

/// Start `cmd` with a CDP pipe on its descriptors 3 (commands in) and 4 (messages out). Returns the child and our
/// ends: the writer to its 3 and the reader from its 4.
#[cfg(unix)]
pub fn spawn(cmd: &mut std::process::Command) -> io::Result<(std::process::Child, std::fs::File, std::fs::File)> {
    use std::os::fd::FromRawFd;
    use std::os::unix::process::CommandExt;

    // Two pipes: commands (we write, Chrome reads on 3) and messages (Chrome writes on 4, we read).
    let (cmd_r, cmd_w) = pipe()?;
    let (msg_r, msg_w) = pipe()?;
    let (child_in, child_out) = (cmd_r, msg_w);
    unsafe {
        cmd.pre_exec(move || {
            // Move both ends above the low numbers first, so putting one on 3 can't overwrite the other.
            let a = libc::fcntl(child_in, libc::F_DUPFD, 10);
            let b = libc::fcntl(child_out, libc::F_DUPFD, 10);
            if a < 0 || b < 0 || libc::dup2(a, 3) < 0 || libc::dup2(b, 4) < 0 {
                return Err(io::Error::last_os_error());
            }
            libc::close(a);
            libc::close(b);
            Ok(())
        });
    }
    let child = cmd.spawn();
    // Chrome's ends are only Chrome's now.
    unsafe {
        libc::close(child_in);
        libc::close(child_out);
    }
    let child = match child {
        Ok(c) => c,
        Err(e) => {
            unsafe {
                libc::close(cmd_w);
                libc::close(msg_r);
            }
            return Err(e);
        }
    };
    let writer = unsafe { std::fs::File::from_raw_fd(cmd_w) };
    let reader = unsafe { std::fs::File::from_raw_fd(msg_r) };
    Ok((child, writer, reader))
}

/// A pipe whose two ends close when another program is started (so only the one we hand over leaks into Chrome).
#[cfg(unix)]
fn pipe() -> io::Result<(i32, i32)> {
    let mut fds = [0i32; 2];
    if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    for fd in fds {
        unsafe {
            let flags = libc::fcntl(fd, libc::F_GETFD);
            libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC);
        }
    }
    Ok((fds[0], fds[1]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cdp::{Receiver, Sender};

    #[test]
    fn messages_end_with_a_nul_byte() {
        let mut out = Vec::new();
        PipeSender::new(&mut out).send("{\"id\":1}").unwrap();
        PipeSender::new(&mut out).send("{\"id\":2}").unwrap();
        assert_eq!(out, b"{\"id\":1}\0{\"id\":2}\0");
        let mut r = PipeReceiver::new(&out[..]);
        assert_eq!(r.recv().unwrap().as_deref(), Some("{\"id\":1}"));
        assert_eq!(r.recv().unwrap().as_deref(), Some("{\"id\":2}"));
        assert_eq!(r.recv().unwrap(), None);
    }

    /// A child started with the pipe finds it on 3 and 4: `cat` from 3 to 4 echoes what we send.
    #[cfg(unix)]
    #[test]
    fn the_child_gets_the_pipe_on_3_and_4() {
        let mut cmd = std::process::Command::new("/bin/sh");
        cmd.args(["-c", "cat <&3 >&4"]);
        let (mut child, w, r) = spawn(&mut cmd).unwrap();
        let mut s = PipeSender::new(w);
        let mut rx = PipeReceiver::new(r);
        s.send("hello").unwrap();
        assert_eq!(rx.recv().unwrap().as_deref(), Some("hello"));
        drop(s);
        assert_eq!(rx.recv().unwrap(), None);
        child.wait().unwrap();
    }
}
