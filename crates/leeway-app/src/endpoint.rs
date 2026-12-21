//! How a long-lived Leeway program on this computer takes connections from the person's other Leeway programs: the
//! app daemon ([`crate::daemon`]) from the desktop app, the terminal keeper ([`crate::keeper`]) from the daemon.
//!
//! * macOS and Linux: a socket, `NAME.sock`, in a folder only this user can open, the socket itself 0600; a connection
//!   from another user is closed before anything is read.
//! * Windows: 127.0.0.1 on a free port, written with a random token to `NAME.addr`; a connection whose first line
//!   isn't the token is closed.
//!
//! One program serves each name: it holds a lock on `NAME.lock` beside the socket while it does.

use std::io;
#[cfg(windows)]
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
#[cfg(windows)]
use std::time::Duration;

#[cfg(unix)]
pub type Stream = std::os::unix::net::UnixStream;
#[cfg(windows)]
pub type Stream = std::net::TcpStream;

/// How long a new connection may take to send its token (Windows).
#[cfg(windows)]
const TOKEN_WAIT: Duration = Duration::from_secs(5);

/// A name served in a folder.
#[derive(Clone, Debug)]
pub struct Endpoint {
    pub dir: PathBuf,
    pub name: String,
}

impl Endpoint {
    /// `name` in this user's folder for them: `~/.leeway/run`, or on macOS and Linux `/tmp/leeway-UID` when that
    /// path is too long for a socket (104 bytes on macOS).
    pub fn standard(name: &str) -> Endpoint {
        Endpoint { dir: standard_dir(&format!("{name}.sock")), name: name.to_string() }
    }

    pub fn at(dir: &Path, name: &str) -> Endpoint {
        Endpoint { dir: dir.to_path_buf(), name: name.to_string() }
    }

    pub fn lock_path(&self) -> PathBuf {
        self.dir.join(format!("{}.lock", self.name))
    }

    /// The file a client finds the server by: the socket, or on Windows the address.
    pub fn file(&self) -> PathBuf {
        #[cfg(unix)]
        {
            self.dir.join(format!("{}.sock", self.name))
        }
        #[cfg(windows)]
        {
            self.dir.join(format!("{}.addr", self.name))
        }
    }

    /// Make the folder, closed to other users.
    pub fn make(&self) -> io::Result<()> {
        #[cfg(unix)]
        {
            crate::hostd::private_dir(&self.dir)
        }
        #[cfg(windows)]
        {
            std::fs::create_dir_all(&self.dir)
        }
    }

    /// Take the lock that makes this program the only one serving the name; `None` when another holds it. Held
    /// until the file is dropped.
    pub fn lock(&self) -> io::Result<Option<std::fs::File>> {
        take_lock(&self.lock_path())
    }

    /// Listen and give each connection of this user to `serve`, on a thread of its own. Returns the file clients
    /// find it by, which the server removes when it stops serving.
    #[cfg(unix)]
    pub fn listen(&self, thread: &str, serve: impl Fn(Stream) + Send + Sync + 'static) -> io::Result<PathBuf> {
        use std::os::unix::fs::PermissionsExt;
        let socket = self.file();
        let _ = std::fs::remove_file(&socket);
        let listener = std::os::unix::net::UnixListener::bind(&socket)?;
        std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600))?;
        // SAFETY: geteuid has no preconditions.
        let me = unsafe { libc::geteuid() };
        let serve = std::sync::Arc::new(serve);
        let name = thread.to_string();
        std::thread::Builder::new().name(name.clone()).spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { continue };
                if crate::hostd::peer_uid(&stream).ok() != Some(me) {
                    let _ = stream.shutdown(std::net::Shutdown::Both);
                    continue;
                }
                let serve = serve.clone();
                let _ = std::thread::Builder::new().name(format!("{name}-client")).spawn(move || serve(stream));
            }
        })?;
        Ok(socket)
    }

    #[cfg(windows)]
    pub fn listen(&self, thread: &str, serve: impl Fn(Stream) + Send + Sync + 'static) -> io::Result<PathBuf> {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0))?;
        let port = listener.local_addr()?.port();
        let token = token()?;
        let address = self.file();
        let partial = address.with_extension("addr.new");
        std::fs::write(&partial, format!("{port} {token}\n"))?;
        std::fs::rename(&partial, &address)?;
        let serve = std::sync::Arc::new(serve);
        let name = thread.to_string();
        std::thread::Builder::new().name(name.clone()).spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { continue };
                let (serve, token) = (serve.clone(), token.clone());
                let _ = std::thread::Builder::new().name(format!("{name}-client")).spawn(move || {
                    // The first line is the token; anything else closes the connection.
                    let _ = stream.set_read_timeout(Some(TOKEN_WAIT));
                    let mut first = Vec::new();
                    let mut byte = [0u8; 1];
                    while first.len() <= 128 {
                        match io::Read::read(&mut &stream, &mut byte) {
                            Ok(1) if byte[0] == b'\n' => break,
                            Ok(1) => first.push(byte[0]),
                            _ => return,
                        }
                    }
                    if !same(first.trim_ascii(), token.as_bytes()) {
                        let _ = stream.shutdown(std::net::Shutdown::Both);
                        return;
                    }
                    let _ = stream.set_read_timeout(None);
                    serve(stream);
                });
            }
        })?;
        Ok(address)
    }

    /// Connect to the program serving the name, if one does.
    pub fn connect(&self) -> Option<Stream> {
        #[cfg(unix)]
        {
            Stream::connect(self.file()).ok()
        }
        #[cfg(windows)]
        {
            let text = std::fs::read_to_string(self.file()).ok()?;
            let mut parts = text.split_whitespace();
            let port: u16 = parts.next()?.parse().ok()?;
            let token = parts.next()?;
            let s =
                Stream::connect_timeout(&(std::net::Ipv4Addr::LOCALHOST, port).into(), Duration::from_secs(2)).ok()?;
            let mut w = &s;
            writeln!(w, "{token}").ok()?;
            Some(s)
        }
    }
}

/// `~/.leeway/run`, made absolute, or on macOS and Linux `/tmp/leeway-UID` when `file` in it would make a path too
/// long for a socket.
pub fn standard_dir(file: &str) -> PathBuf {
    let home = leeway_core::config::home().join("run");
    let home = std::path::absolute(&home).unwrap_or(home);
    #[cfg(unix)]
    {
        if home.join(file).as_os_str().len() > 100 {
            // SAFETY: geteuid has no preconditions.
            return PathBuf::from(format!("/tmp/leeway-{}", unsafe { libc::geteuid() }));
        }
    }
    #[cfg(not(unix))]
    let _ = file;
    home
}

/// Take the lock on `path`; `None` when another program holds it.
pub fn take_lock(path: &Path) -> io::Result<Option<std::fs::File>> {
    let f = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(path)?;
    match f.try_lock() {
        Ok(()) => Ok(Some(f)),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(std::fs::TryLockError::Error(e)) => Err(e),
    }
}

#[cfg(windows)]
fn token() -> io::Result<String> {
    use ring::rand::SecureRandom;
    let mut bytes = [0u8; 32];
    ring::rand::SystemRandom::new().fill(&mut bytes).map_err(|_| io::Error::other("no random numbers"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// Whether `a` and `b` are the same, taking as long whatever their first difference.
#[cfg(any(windows, test))]
pub(crate) fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

/// This program's file, to start again: in an AppImage the AppImage file, since the folder the program runs from
/// goes away when it quits.
pub fn this_program() -> io::Result<PathBuf> {
    std::env::var_os("APPIMAGE").map(PathBuf::from).filter(|p| p.is_file()).map_or_else(std::env::current_exe, Ok)
}

/// Start this program again with `args`, on its own: in a session of its own on macOS and Linux, with no console on
/// Windows, so the program that starts it can quit without ending it. Its output goes to `~/.leeway/logs/LOG`.
pub fn start_this_program(args: &[&std::ffi::OsStr], cwd: &Path, log: &str) -> io::Result<()> {
    let mut cmd = Command::new(this_program()?);
    cmd.args(args).current_dir(cwd).stdin(Stdio::null());
    let logs = leeway_core::config::home().join("logs");
    let file = std::fs::create_dir_all(&logs)
        .and_then(|_| std::fs::OpenOptions::new().create(true).append(true).open(logs.join(log)));
    match file {
        Ok(f) => cmd.stdout(f.try_clone()?).stderr(f),
        Err(_) => cmd.stdout(Stdio::null()).stderr(Stdio::null()),
    };
    detach(&mut cmd);
    let mut child = cmd.spawn()?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

#[cfg(unix)]
fn detach(cmd: &mut Command) {
    use std::os::unix::process::CommandExt;
    // SAFETY: setsid is async-signal-safe and touches nothing of the parent.
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

#[cfg(windows)]
fn detach(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_compared_whole() {
        assert!(same(b"abc", b"abc"));
        assert!(!same(b"abc", b"abd"));
        assert!(!same(b"abc", b"ab"));
    }

    #[cfg(unix)]
    #[test]
    fn a_client_reaches_the_server_and_only_one_holds_the_name() {
        use std::io::{BufRead, BufReader, Write};
        let tmp = tempfile::tempdir().unwrap();
        let e = Endpoint::at(tmp.path(), "t-1");
        e.make().unwrap();
        let held = e.lock().unwrap();
        assert!(held.is_some());
        assert!(e.lock().unwrap().is_none());
        e.listen("leeway-test", |s| {
            let mut w = &s;
            let _ = writeln!(w, "hi");
        })
        .unwrap();
        let s = e.connect().unwrap();
        let mut line = String::new();
        BufReader::new(s).read_line(&mut line).unwrap();
        assert_eq!(line, "hi\n");
    }
}
