//! A small WebSocket client, enough for CDP on `--remote-debugging-port` (used where the pipe isn't available, such
//! as Windows): the opening handshake, masked text frames out, and text frames in, with pings answered and
//! fragmented messages joined.

use base64::Engine;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

fn random<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    let _ = ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut b);
    b
}

/// The `Sec-WebSocket-Accept` value a server must answer `key` with.
pub fn accept_for(key: &str) -> String {
    let digest = ring::digest::digest(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY, format!("{key}{GUID}").as_bytes());
    base64::engine::general_purpose::STANDARD.encode(digest.as_ref())
}

/// Connect to `ws://host:port/path` and return its two halves.
pub fn connect(host: &str, port: u16, path: &str) -> io::Result<(WsSender, WsReceiver)> {
    let stream = TcpStream::connect((host, port))?;
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    let key = base64::engine::general_purpose::STANDARD.encode(random::<16>());
    let mut w = stream.try_clone()?;
    write!(
        w,
        "GET {path} HTTP/1.1\r\nHost: {host}:{port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n"
    )?;
    w.flush()?;
    let mut r = BufReader::with_capacity(1 << 20, stream.try_clone()?);
    let mut status = String::new();
    r.read_line(&mut status)?;
    if !status.split_whitespace().nth(1).is_some_and(|c| c == "101") {
        return Err(io::Error::other(format!("the WebSocket handshake failed: {}", status.trim())));
    }
    let mut accepted = false;
    loop {
        let mut line = String::new();
        if r.read_line(&mut line)? == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("sec-websocket-accept") && v.trim() == accept_for(&key) {
                accepted = true;
            }
        }
    }
    if !accepted {
        return Err(io::Error::other("the WebSocket handshake answered with the wrong key"));
    }
    stream.set_read_timeout(None)?;
    let w = Arc::new(Mutex::new(w));
    Ok((WsSender { w: w.clone() }, WsReceiver { r, w }))
}

/// Encode one masked client frame.
pub fn frame(opcode: u8, payload: &[u8], mask: [u8; 4]) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len() + 14);
    out.push(0x80 | opcode);
    let n = payload.len();
    if n < 126 {
        out.push(0x80 | n as u8);
    } else if n <= u16::MAX as usize {
        out.push(0x80 | 126);
        out.extend_from_slice(&(n as u16).to_be_bytes());
    } else {
        out.push(0x80 | 127);
        out.extend_from_slice(&(n as u64).to_be_bytes());
    }
    out.extend_from_slice(&mask);
    out.extend(payload.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
    out
}

/// Read one frame: (fin, opcode, payload), unmasking it if the server masked it.
pub fn read_frame(r: &mut impl Read) -> io::Result<(bool, u8, Vec<u8>)> {
    let mut h = [0u8; 2];
    r.read_exact(&mut h)?;
    let fin = h[0] & 0x80 != 0;
    let opcode = h[0] & 0x0f;
    let masked = h[1] & 0x80 != 0;
    let mut len = (h[1] & 0x7f) as u64;
    if len == 126 {
        let mut b = [0u8; 2];
        r.read_exact(&mut b)?;
        len = u16::from_be_bytes(b) as u64;
    } else if len == 127 {
        let mut b = [0u8; 8];
        r.read_exact(&mut b)?;
        len = u64::from_be_bytes(b);
    }
    if len > 512 << 20 {
        return Err(io::Error::other("a WebSocket message over 512 MB"));
    }
    let mut mask = [0u8; 4];
    if masked {
        r.read_exact(&mut mask)?;
    }
    let mut payload = vec![0u8; len as usize];
    r.read_exact(&mut payload)?;
    if masked {
        for (i, b) in payload.iter_mut().enumerate() {
            *b ^= mask[i % 4];
        }
    }
    Ok((fin, opcode, payload))
}

pub struct WsSender {
    w: Arc<Mutex<TcpStream>>,
}

impl crate::cdp::Sender for WsSender {
    fn send(&mut self, message: &str) -> io::Result<()> {
        let f = frame(1, message.as_bytes(), random::<4>());
        let mut w = self.w.lock().map_err(|_| io::Error::other("poisoned"))?;
        w.write_all(&f)?;
        w.flush()
    }
}

pub struct WsReceiver {
    r: BufReader<TcpStream>,
    w: Arc<Mutex<TcpStream>>,
}

impl crate::cdp::Receiver for WsReceiver {
    fn recv(&mut self) -> io::Result<Option<String>> {
        let mut message = Vec::new();
        loop {
            let (fin, opcode, payload) = match read_frame(&mut self.r) {
                Ok(f) => f,
                Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
                Err(e) => return Err(e),
            };
            match opcode {
                0x8 => return Ok(None),
                0x9 => {
                    let f = frame(0xA, &payload, random::<4>());
                    if let Ok(mut w) = self.w.lock() {
                        let _ = w.write_all(&f);
                    }
                }
                0xA => {}
                _ => {
                    message.extend_from_slice(&payload);
                    if fin {
                        return Ok(Some(String::from_utf8_lossy(&message).into_owned()));
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cdp::{Receiver, Sender};
    use std::net::TcpListener;

    #[test]
    fn the_accept_key_matches_the_rfc_example() {
        assert_eq!(accept_for("dGhlIHNhbXBsZSBub25jZQ=="), "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
    }

    #[test]
    fn frames_round_trip_at_every_length_encoding() {
        for n in [0usize, 5, 125, 126, 300, 70_000] {
            let payload: Vec<u8> = (0..n).map(|i| (i % 251) as u8).collect();
            let f = frame(1, &payload, [1, 2, 3, 4]);
            let (fin, op, back) = read_frame(&mut &f[..]).unwrap();
            assert!(fin);
            assert_eq!(op, 1);
            assert_eq!(back, payload);
        }
    }

    /// A tiny server: answers the handshake, pings, sends a message in two fragments, then echoes one back.
    #[test]
    fn talks_to_a_server() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (s, _) = listener.accept().unwrap();
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut w = s;
            let mut key = String::new();
            loop {
                let mut line = String::new();
                r.read_line(&mut line).unwrap();
                if line.trim().is_empty() {
                    break;
                }
                if let Some(v) = line.strip_prefix("Sec-WebSocket-Key:") {
                    key = v.trim().to_string();
                }
            }
            write!(w, "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n", accept_for(&key)).unwrap();
            w.write_all(&[0x89, 2, b'h', b'i']).unwrap(); // ping
            w.write_all(&[0x01, 3, b'a', b'b', b'c']).unwrap(); // first fragment
            w.write_all(&[0x80, 2, b'd', b'e']).unwrap(); // last fragment
            let (_, op, pong) = read_frame(&mut r).unwrap();
            assert_eq!((op, &pong[..]), (0xA, &b"hi"[..]));
            let (_, op, msg) = read_frame(&mut r).unwrap();
            assert_eq!((op, &msg[..]), (1, &b"back"[..]));
            w.write_all(&[0x88, 0]).unwrap();
        });
        let (mut tx, mut rx) = connect("127.0.0.1", port, "/devtools/browser/x").unwrap();
        assert_eq!(rx.recv().unwrap().as_deref(), Some("abcde"));
        tx.send("back").unwrap();
        assert_eq!(rx.recv().unwrap(), None);
        server.join().unwrap();
    }
}
