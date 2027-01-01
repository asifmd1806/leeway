//! Terminals the window shows: interactive shells in a folder on a host (see [`leeway_host`]), on this computer or,
//! for a project kept on another computer, over SSH there. They belong to the backend, not to one window: they keep
//! running while the window switches sessions, and a window that reloads (the web app's page) finds them again with
//! `terminal_list` and their recent output with `terminal_buffer`.
//!
//! What a shell prints reaches the window as events, the same way a session's do (Tauri events in the desktop app, the
//! event stream in the web app):
//!
//! * `{"kind": "terminal_output", "terminal": 3, "data": "<base64>", "end": 18234}`: bytes, as printed (UTF-8 may be
//!   split between events); `end` counts every byte the terminal has printed so far, through this chunk, so a window
//!   that also asked for the buffer can drop what it already has.
//! * `{"kind": "terminal_exit", "terminal": 3, "code": 0}`: the shell ended (the terminal stays listed until closed).
//! * `{"kind": "terminals_reload"}`: a host's terminals may have changed while its connection was down (see
//!   [`HostTerms`]): the window lists them again and refills each from its buffer.
//!
//! In the desktop app, terminals on this computer run in the terminal keeper instead (see [`crate::keeper`]), so they
//! keep running when the app quits.
//!
//! Each terminal also keeps its screen, as a terminal would draw it (see [`Screen`]): once it has printed more than its
//! kept output holds, a window that opens it again gets its screen and the lines above it instead of the output's tail,
//! so a full-screen program (vim, htop, less) and the modes it set (the alternate screen, its keys, bracketed paste,
//! the mouse) come back as they are, not from the middle of what it printed.
//!
//! A project kept on an SSH host opens its terminals in Leeway's daemon there, not over `ssh` from here, so they keep
//! running when this computer goes away. The window knows them by ids from the same count as this computer's;
//! [`HostTerms`] keeps which host terminal each one is.

use crate::backend::{Res, Sink};
use crate::util::{b64, err};
use alacritty_terminal::event::VoidListener;
use alacritty_terminal::grid::{Dimensions, Row as AlacrittyRow};
use alacritty_terminal::index::Line;
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::{Config, Term as Core, TermMode};
use alacritty_terminal::vte::ansi::{Color, NamedColor, Processor};
use encoding_rs::{EncoderResult, Encoding, UTF_8};
use leeway_host::pty::{self, Killer, Resizer, Shell, Size};
use leeway_host::Place;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::borrow::Cow;
use std::collections::{BTreeMap, VecDeque};
use std::io::{Read, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// How much of a terminal's output is kept for a window that opens it again: room for the lines the person asked
/// to keep (Settings > Appearance > Terminal), at about 160 bytes a line with its colors, between 1 and 16 MB.
pub fn kept_bytes(lines: u32) -> usize {
    (lines as usize).saturating_mul(160).clamp(1 << 20, 16 << 20)
}

/// How many terminals may be open at once.
const MAX_TERMINALS: usize = 16;

/// A terminal as the window lists it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TerminalInfo {
    pub id: u64,
    /// A short name for its tab: the project's name, or the folder's.
    pub title: String,
    /// Where it runs: a path, or `host:path`.
    pub folder: String,
    /// The computer: "this computer", or the SSH destination.
    pub host: String,
    pub remote: bool,
    /// The project it was opened for, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<String>,
    pub cols: u16,
    pub rows: u16,
    /// The shell's exit code, once it has ended.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exited: Option<u32>,
}

/// A terminal's recent output, for a window that opens it again.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Buffer {
    /// Base64 of what it printed, while the kept output holds all of it; else of its screen (see `screen`).
    pub data: String,
    /// Every byte it has printed so far (as in `terminal_output` events).
    pub end: u64,
    /// `data` is the terminal's screen as of `end`, with the lines above it, written as UTF-8 escape codes that draw it
    /// on a terminal that was just reset, rather than the output itself (which may be in another character set).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub screen: bool,
}

struct Scroll {
    bytes: VecDeque<u8>,
    end: u64,
    /// How many bytes `bytes` holds at most.
    keep: usize,
    screen: Screen,
}

/// How many lines above the screen a terminal's [`Screen`] keeps at most: a line takes 24 bytes a column.
const SCREEN_LINES: usize = 2_000;

/// A terminal's screen and the lines above it, kept as a terminal draws them (Alacritty's terminal core), so that a
/// window opening the terminal again can be given them when the output it printed no longer fits in what is kept.
pub struct Screen {
    term: Core<VoidListener>,
    parser: Processor,
}

/// A screen's size, as the terminal core takes it.
struct Grid(Size);

impl Dimensions for Grid {
    fn total_lines(&self) -> usize {
        usize::from(self.0.rows)
    }
    fn screen_lines(&self) -> usize {
        usize::from(self.0.rows)
    }
    fn columns(&self) -> usize {
        usize::from(self.0.cols)
    }
}

impl Screen {
    /// A screen of `size`, keeping up to `lines` lines above it (100 to [`SCREEN_LINES`]).
    pub fn new(size: Size, lines: usize) -> Screen {
        let config = Config { scrolling_history: lines.clamp(100, SCREEN_LINES), ..Config::default() };
        Screen { term: Core::new(config, &Grid(size.clamped()), VoidListener), parser: Processor::new() }
    }

    pub fn print(&mut self, bytes: &[u8]) {
        self.parser.advance(&mut self.term, bytes);
    }

    pub fn resize(&mut self, size: Size) {
        self.term.resize(Grid(size.clamped()));
    }

    /// Escape codes that draw this screen on a terminal just reset: the lines above it first, so they end up in its
    /// scrollback, then the screen itself, the cursor and the modes programs set.
    pub fn draw(&self) -> Vec<u8> {
        let grid = self.term.grid();
        let mode = *self.term.mode();
        let rows = grid.screen_lines();
        let above = grid.history_size();
        let mut out = Vec::new();
        if mode.contains(TermMode::ALT_SCREEN) {
            // A full-screen program: its screen, on the alternate screen as it was.
            out.extend_from_slice(b"\x1b[?1049h");
        } else if above > 0 {
            // The lines above the screen, oldest first, then up off the screen into the scrollback: from wherever they
            // end, a line short of a screen's height of new lines moves every one of them up off it.
            for line in (1..=above).rev() {
                let row = &grid[Line(-(line as i32))];
                write_row(row, &mut out);
                if !wrapped(row) {
                    out.extend_from_slice(b"\x1b[0m\r\n");
                }
            }
            out.extend_from_slice(b"\x1b[0m");
            out.extend(std::iter::repeat_n(b'\n', rows.saturating_sub(1)));
            out.push(b'\r');
        }
        // The screen, from its top left corner.
        out.extend_from_slice(b"\x1b[0m\x1b[H\x1b[2J");
        for line in 0..rows {
            let row = &grid[Line(line as i32)];
            out.extend_from_slice(format!("\x1b[{};1H", line + 1).as_bytes());
            write_row(row, &mut out);
        }
        out.extend_from_slice(b"\x1b[0m");
        let cursor = grid.cursor.point;
        out.extend_from_slice(format!("\x1b[{};{}H", cursor.line.0 + 1, cursor.column.0 + 1).as_bytes());
        // The modes programs set, which decide what keys and the mouse send.
        for (on, set) in [
            (mode.contains(TermMode::APP_CURSOR), "\x1b[?1h"),
            (mode.contains(TermMode::APP_KEYPAD), "\x1b="),
            (mode.contains(TermMode::BRACKETED_PASTE), "\x1b[?2004h"),
            (mode.contains(TermMode::MOUSE_REPORT_CLICK), "\x1b[?1000h"),
            (mode.contains(TermMode::MOUSE_DRAG), "\x1b[?1002h"),
            (mode.contains(TermMode::MOUSE_MOTION), "\x1b[?1003h"),
            (mode.contains(TermMode::SGR_MOUSE), "\x1b[?1006h"),
            (mode.contains(TermMode::FOCUS_IN_OUT), "\x1b[?1004h"),
            (!mode.contains(TermMode::LINE_WRAP), "\x1b[?7l"),
            (!mode.contains(TermMode::SHOW_CURSOR), "\x1b[?25l"),
        ] {
            if on {
                out.extend_from_slice(set.as_bytes());
            }
        }
        out
    }
}

/// Whether a row goes on onto the next one.
fn wrapped(row: &AlacrittyRow<Cell>) -> bool {
    row.last().is_some_and(|c| c.flags.contains(Flags::WRAPLINE))
}

/// A row's text, with its colors and styles in SGR codes: all of it when it goes on onto the next row, else up to the
/// last column with something drawn in it or a background color.
fn write_row(row: &AlacrittyRow<Cell>, out: &mut Vec<u8>) {
    let blank = |c: &Cell| c.c == ' ' && c.bg == Color::Named(NamedColor::Background) && c.extra.is_none();
    let cells: Vec<&Cell> = row.into_iter().collect();
    let end = if wrapped(row) { cells.len() } else { cells.iter().rposition(|c| !blank(c)).map_or(0, |i| i + 1) };
    let mut style = String::new();
    for cell in &cells[..end] {
        if cell.flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
            continue;
        }
        let next = sgr(cell);
        if next != style {
            out.extend_from_slice(next.as_bytes());
            style = next;
        }
        let mut text = [0u8; 4];
        out.extend_from_slice(cell.c.encode_utf8(&mut text).as_bytes());
        for c in cell.zerowidth().unwrap_or_default() {
            out.extend_from_slice(c.encode_utf8(&mut text).as_bytes());
        }
    }
}

/// The SGR codes that set `cell`'s colors and styles from none.
fn sgr(cell: &Cell) -> String {
    let mut codes = vec!["0".to_string()];
    for (flag, code) in [
        (Flags::BOLD, "1"),
        (Flags::DIM, "2"),
        (Flags::ITALIC, "3"),
        (Flags::UNDERLINE, "4"),
        (Flags::INVERSE, "7"),
        (Flags::HIDDEN, "8"),
        (Flags::STRIKEOUT, "9"),
    ] {
        if cell.flags.contains(flag) {
            codes.push(code.into());
        }
    }
    for (color, base) in [(cell.fg, 30u16), (cell.bg, 40u16)] {
        let index = match color {
            Color::Named(n) if (n as usize) < 16 => Some(n as usize),
            // The dim colors are the plain ones, drawn dim.
            Color::Named(n)
                if (NamedColor::DimBlack as usize..=NamedColor::DimWhite as usize).contains(&(n as usize)) =>
            {
                Some(n as usize - NamedColor::DimBlack as usize)
            }
            Color::Named(_) => None,
            Color::Indexed(i) => Some(usize::from(i)),
            Color::Spec(rgb) => {
                codes.push(format!("{};2;{};{};{}", base + 8, rgb.r, rgb.g, rgb.b));
                None
            }
        };
        match index {
            Some(i) if i < 8 => codes.push((base as usize + i).to_string()),
            Some(i) if i < 16 => codes.push((base as usize + 60 + i - 8).to_string()),
            Some(i) => codes.push(format!("{};5;{i}", base + 8)),
            None => {}
        }
    }
    format!("\x1b[{}m", codes.join(";"))
}

struct Term {
    info: Mutex<TerminalInfo>,
    writer: Mutex<Option<Box<dyn Write + Send>>>,
    resizer: Mutex<Option<Resizer>>,
    killer: Mutex<Killer>,
    scroll: Mutex<Scroll>,
}

/// The backend's open terminals.
pub struct Terminals {
    next: AtomicU64,
    list: Mutex<BTreeMap<u64, Arc<Term>>>,
    sink: Sink,
}

/// `text` in `charset`: what is typed reaches the shell in the character set it expects. A character the set can't
/// hold goes as `?`, as a terminal set to that character set would send it.
pub fn encode<'a>(text: &'a str, charset: Option<&str>) -> Cow<'a, [u8]> {
    let enc = charset.and_then(|c| Encoding::for_label(c.trim().as_bytes())).unwrap_or(UTF_8).output_encoding();
    if enc == UTF_8 || text.is_ascii() && enc.is_ascii_compatible() {
        return Cow::Borrowed(text.as_bytes());
    }
    let mut encoder = enc.new_encoder();
    let mut out = Vec::with_capacity(text.len() + 16);
    let mut rest = text;
    loop {
        let need = encoder.max_buffer_length_from_utf8_without_replacement(rest.len()).unwrap_or(rest.len() * 4 + 16);
        out.reserve(need);
        let (result, read) = encoder.encode_from_utf8_to_vec_without_replacement(rest, &mut out, true);
        rest = &rest[read..];
        match result {
            EncoderResult::InputEmpty => break,
            EncoderResult::OutputFull => {}
            EncoderResult::Unmappable(_) => out.push(b'?'),
        }
    }
    Cow::Owned(out)
}

impl Terminals {
    pub fn new(sink: Sink) -> Terminals {
        Terminals { next: AtomicU64::new(0), list: Mutex::new(BTreeMap::new()), sink }
    }

    /// A new id from the same count as this computer's terminals, for a host's terminal (see [`HostTerms`]).
    pub fn new_id(&self) -> u64 {
        self.next.fetch_add(1, Ordering::SeqCst) + 1
    }

    fn get(&self, id: u64) -> Res<Arc<Term>> {
        self.list.lock().map_err(err)?.get(&id).cloned().ok_or_else(|| format!("no terminal {id}"))
    }

    /// Start a shell in `place`, sized `cols`×`rows`, keeping the last `keep` bytes it prints (see [`kept_bytes`]).
    pub fn open(
        &self,
        place: &Place,
        title: &str,
        project: Option<String>,
        size: Size,
        shell: &Shell,
        keep: usize,
    ) -> Res<TerminalInfo> {
        self.open_for(place, title, project, None, size, shell, keep)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn open_for(
        &self,
        place: &Place,
        title: &str,
        project: Option<String>,
        space: Option<String>,
        size: Size,
        shell: &Shell,
        keep: usize,
    ) -> Res<TerminalInfo> {
        leeway_core::config::WorkspaceOwner::checked(project.as_deref(), space.as_deref()).map_err(err)?;
        if self.running() >= MAX_TERMINALS {
            return Err(format!("{MAX_TERMINALS} terminals are open already; close one first"));
        }
        let size = size.clamped();
        let started = pty::spawn(place, size, shell)
            .map_err(|e| format!("couldn't open a terminal in {}: {e}", place.label()))?;
        let id = self.new_id();
        let info = TerminalInfo {
            id,
            title: if title.trim().is_empty() { place.name() } else { title.trim().to_string() },
            folder: place.label(),
            host: place.host.label(),
            remote: !place.host.is_local(),
            project,
            space,
            cols: size.cols,
            rows: size.rows,
            exited: None,
        };
        let pty::Terminal { mut reader, writer, resizer, mut process } = started;
        let term = Arc::new(Term {
            info: Mutex::new(info.clone()),
            writer: Mutex::new(Some(writer)),
            resizer: Mutex::new(Some(resizer)),
            killer: Mutex::new(process.killer()),
            scroll: Mutex::new(Scroll {
                bytes: VecDeque::new(),
                end: 0,
                keep: keep.max(1),
                screen: Screen::new(size, keep / 160),
            }),
        });
        self.list.lock().map_err(err)?.insert(id, term.clone());

        // The reader: everything the shell prints, into the scrollback and out to the window.
        let (done_tx, done_rx) = mpsc::channel::<()>();
        let (t, sink) = (term.clone(), self.sink.clone());
        let _ = std::thread::Builder::new().name(format!("leeway-terminal-{id}")).spawn(move || {
            let mut buf = vec![0u8; 32 * 1024];
            loop {
                let n = match reader.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => n,
                };
                let chunk = &buf[..n];
                let end = {
                    let Ok(mut s) = t.scroll.lock() else { break };
                    s.bytes.extend(chunk);
                    let over = s.bytes.len().saturating_sub(s.keep);
                    s.bytes.drain(..over);
                    s.end += n as u64;
                    s.screen.print(chunk);
                    s.end
                };
                sink(json!({"kind": "terminal_output", "terminal": id, "data": b64(chunk), "end": end}));
            }
            let _ = done_tx.send(());
        });

        // The waiter: when the shell ends, let the last output through, close the terminal's side and say so.
        let (t, sink) = (term, self.sink.clone());
        let _ = std::thread::Builder::new().name(format!("leeway-terminal-{id}-wait")).spawn(move || {
            let code = process.wait().unwrap_or(1);
            let _ = done_rx.recv_timeout(Duration::from_millis(500));
            if let Ok(mut w) = t.writer.lock() {
                w.take();
            }
            if let Ok(mut r) = t.resizer.lock() {
                r.take();
            }
            if let Ok(mut i) = t.info.lock() {
                i.exited = Some(code);
            }
            sink(json!({"kind": "terminal_exit", "terminal": id, "code": code}));
        });
        Ok(info)
    }

    /// Type into a terminal: what the person typed or pasted, as the terminal view sends it, in `charset` (a WHATWG
    /// encoding name; UTF-8 when it is None or unknown).
    pub fn write(&self, id: u64, data: &str, charset: Option<&str>) -> Res<()> {
        let t = self.get(id)?;
        let bytes = encode(data, charset);
        let mut w = t.writer.lock().map_err(err)?;
        let w = w.as_mut().ok_or("the terminal has ended")?;
        w.write_all(&bytes).and_then(|_| w.flush()).map_err(err)
    }

    pub fn resize(&self, id: u64, size: Size) -> Res<()> {
        let t = self.get(id)?;
        let size = size.clamped();
        if let Some(r) = t.resizer.lock().map_err(err)?.as_ref() {
            r.resize(size).map_err(err)?;
        }
        t.scroll.lock().map_err(err)?.screen.resize(size);
        let mut i = t.info.lock().map_err(err)?;
        (i.cols, i.rows) = (size.cols, size.rows);
        Ok(())
    }

    /// Close a terminal: its shell is stopped if still running, and it leaves the list.
    pub fn close(&self, id: u64) -> Res<()> {
        let t = self.list.lock().map_err(err)?.remove(&id).ok_or_else(|| format!("no terminal {id}"))?;
        if t.info.lock().map_err(err)?.exited.is_none() {
            let _ = t.killer.lock().map_err(err)?.kill();
        }
        Ok(())
    }

    /// How many shells are still running.
    pub fn running(&self) -> usize {
        self.list
            .lock()
            .map(|l| l.values().filter(|t| t.info.lock().is_ok_and(|i| i.exited.is_none())).count())
            .unwrap_or(0)
    }

    /// The open terminals, oldest first.
    pub fn list(&self) -> Res<Vec<TerminalInfo>> {
        let list = self.list.lock().map_err(err)?;
        Ok(list.values().filter_map(|t| t.info.lock().ok().map(|i| i.clone())).collect())
    }

    /// A terminal's recent output: all it printed while that is kept, else its screen (see [`Buffer::screen`]).
    pub fn buffer(&self, id: u64) -> Res<Buffer> {
        let t = self.get(id)?;
        let s = t.scroll.lock().map_err(err)?;
        if s.end > s.bytes.len() as u64 {
            let end = s.end;
            return Ok(Buffer { data: b64(&s.screen.draw()), end, screen: true });
        }
        let (a, b) = s.bytes.as_slices();
        let mut all = Vec::with_capacity(a.len() + b.len());
        all.extend_from_slice(a);
        all.extend_from_slice(b);
        Ok(Buffer { data: b64(&all), end: s.end, screen: false })
    }
}

/// The window's terminals that run on SSH hosts: the window's id for each, and which host and which of the host's
/// terminals it is. Kept while the app runs, through dropped connections; a host whose daemon started again has lost
/// its terminals, and they are forgotten.
#[derive(Default)]
pub struct HostTerms {
    list: Mutex<BTreeMap<u64, (String, u64)>>,
}

impl HostTerms {
    pub fn add(&self, id: u64, key: &str, theirs: u64) {
        if let Ok(mut l) = self.list.lock() {
            l.insert(id, (key.to_string(), theirs));
        }
    }

    /// The host and the host's own id of the window's terminal `id`, when it runs on a host.
    pub fn find(&self, id: u64) -> Option<(String, u64)> {
        self.list.lock().ok()?.get(&id).cloned()
    }

    /// The window's id for host `key`'s terminal `theirs`, when the window knows it.
    pub fn ours(&self, key: &str, theirs: u64) -> Option<u64> {
        let l = self.list.lock().ok()?;
        l.iter().find(|(_, (k, t))| k == key && *t == theirs).map(|(id, _)| *id)
    }

    pub fn remove(&self, id: u64) {
        if let Ok(mut l) = self.list.lock() {
            l.remove(&id);
        }
    }

    /// Forget host `key`'s terminals but those in `keep` (the host's own ids).
    pub fn keep_only(&self, key: &str, keep: &[u64]) {
        if let Ok(mut l) = self.list.lock() {
            l.retain(|_, (k, t)| k != key || keep.contains(t));
        }
    }

    /// A host terminal's event made the window's: its terminal id is the window's, or None when the window doesn't
    /// know that terminal (one this computer didn't open, until the window lists the host's terminals).
    pub fn localize(&self, key: &str, mut ev: serde_json::Value) -> Option<serde_json::Value> {
        let theirs = ev.get("terminal")?.as_u64()?;
        let ours = self.ours(key, theirs)?;
        ev["terminal"] = ours.into();
        Some(ev)
    }
}

impl Drop for Terminals {
    fn drop(&mut self) {
        if let Ok(list) = self.list.lock() {
            for t in list.values() {
                if let Ok(mut k) = t.killer.lock() {
                    let _ = k.kill();
                }
            }
        }
    }
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use base64::Engine as _;
    use serde_json::Value;
    use std::time::Instant;

    fn collect() -> (Sink, Arc<Mutex<Vec<Value>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let s = seen.clone();
        (Arc::new(move |v: Value| s.lock().unwrap().push(v)), seen)
    }

    fn until(seen: &Arc<Mutex<Vec<Value>>>, f: impl Fn(&[Value]) -> bool) {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(10) {
            if f(&seen.lock().unwrap()) {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("events: {:?}", seen.lock().unwrap());
    }

    fn output(events: &[Value], id: u64) -> String {
        let bytes: Vec<u8> = events
            .iter()
            .filter(|v| v["kind"] == "terminal_output" && v["terminal"] == id)
            .flat_map(|v| base64::engine::general_purpose::STANDARD.decode(v["data"].as_str().unwrap()).unwrap())
            .collect();
        String::from_utf8_lossy(&bytes).into_owned()
    }

    #[test]
    fn a_terminal_runs_streams_and_ends() {
        let dir = tempfile::tempdir().unwrap();
        let (sink, seen) = collect();
        let terms = Terminals::new(sink);
        let shell = Shell { program: Some("/bin/sh".into()), ..Default::default() };
        let info = terms
            .open(
                &Place::local(dir.path()),
                "",
                Some("p1".into()),
                Size { cols: 80, rows: 24 },
                &shell,
                kept_bytes(10_000),
            )
            .unwrap();
        assert_eq!(info.title, dir.path().file_name().unwrap().to_string_lossy());
        assert!(!info.remote && info.host == "this computer" && info.project.as_deref() == Some("p1"));
        terms.resize(info.id, Size { cols: 120, rows: 40 }).unwrap();
        terms.write(info.id, "echo hel''lo; stty size\n", None).unwrap();
        until(&seen, |e| output(e, info.id).contains("hello") && output(e, info.id).contains("40 120"));
        let buf = terms.buffer(info.id).unwrap();
        let bytes = base64::engine::general_purpose::STANDARD.decode(&buf.data).unwrap();
        assert_eq!(buf.end, bytes.len() as u64);
        assert!(String::from_utf8_lossy(&bytes).contains("hello"));
        terms.write(info.id, "exit 3\n", Some("utf-8")).unwrap();
        until(&seen, |e| e.iter().any(|v| v["kind"] == "terminal_exit" && v["code"] == 3));
        assert_eq!(terms.list().unwrap()[0].exited, Some(3));
        assert!(terms.write(info.id, "x", None).is_err());
        terms.close(info.id).unwrap();
        assert!(terms.list().unwrap().is_empty());
        assert!(terms.close(info.id).is_err());
    }

    #[test]
    fn closing_stops_a_running_shell() {
        let dir = tempfile::tempdir().unwrap();
        let (sink, seen) = collect();
        let terms = Terminals::new(sink);
        let shell = Shell { program: Some("/bin/sh".into()), ..Default::default() };
        let info = terms
            .open(&Place::local(dir.path()), "x", None, Size { cols: 80, rows: 24 }, &shell, kept_bytes(10_000))
            .unwrap();
        terms.write(info.id, "sleep 30\n", None).unwrap();
        std::thread::sleep(Duration::from_millis(200));
        terms.close(info.id).unwrap();
        until(&seen, |e| e.iter().any(|v| v["kind"] == "terminal_exit" && v["terminal"] == info.id));
    }

    /// What `bytes` leave on a fresh screen of `size`: the lines above it, the screen's lines, the cursor, and whether
    /// it is the alternate screen, colors aside.
    fn seen(bytes: &[u8], size: Size) -> (Vec<String>, Vec<String>, (i32, usize), bool) {
        let mut screen = Screen::new(size, 1000);
        screen.print(bytes);
        let grid = screen.term.grid();
        let text = |line: i32| -> String {
            grid[Line(line)].into_iter().map(|c| c.c).collect::<String>().trim_end().to_string()
        };
        let above = (1..=grid.history_size() as i32).rev().map(|l| text(-l)).collect();
        let shown = (0..grid.screen_lines() as i32).map(text).collect();
        let cursor = (grid.cursor.point.line.0, grid.cursor.point.column.0);
        (above, shown, cursor, screen.term.mode().contains(TermMode::ALT_SCREEN))
    }

    #[test]
    fn a_screen_is_drawn_again_as_it_was() {
        let size = Size { cols: 20, rows: 5 };
        let mut out = Vec::new();
        for i in 0..40 {
            out.extend(format!("\x1b[1;3{}mline {i}\x1b[0m ✅\r\n", i % 8).as_bytes());
        }
        out.extend(b"a line long enough to wrap onto the next row\r\n$ ls");
        let mut screen = Screen::new(size, 100);
        screen.print(&out);
        let drawn = screen.draw();
        let before = seen(&out, size);
        assert_eq!(seen(&drawn, size), before);
        assert_eq!(before.0[..2], ["line 0 ✅", "line 1 ✅"]);
        assert_eq!(before.1.last().map(String::as_str), Some("$ ls"));

        // A full-screen program is drawn on the alternate screen, with the keys it asked for.
        let mut screen = Screen::new(size, 100);
        let program = b"\x1b[?1049h\x1b[?1h\x1b[?2004h\x1b[2J\x1b[H\x1b[7m htop \x1b[0m\x1b[3;5Hcpu 3%";
        screen.print(program);
        let drawn = screen.draw();
        let again = seen(&drawn, size);
        assert!(again.3);
        assert_eq!((again.1, again.2), (seen(program, size).1, seen(program, size).2));
        let mut check = Screen::new(size, 100);
        check.print(&drawn);
        let mode = *check.term.mode();
        assert!(mode.contains(TermMode::APP_CURSOR) && mode.contains(TermMode::BRACKETED_PASTE));
    }

    #[test]
    fn a_window_gets_the_screen_once_the_output_no_longer_fits() {
        let dir = tempfile::tempdir().unwrap();
        let (sink, seen_events) = collect();
        let terms = Terminals::new(sink);
        let shell = Shell { program: Some("/bin/sh".into()), ..Default::default() };
        let info = terms.open(&Place::local(dir.path()), "", None, Size { cols: 80, rows: 24 }, &shell, 1024).unwrap();
        terms.write(info.id, "echo first-$((1+1))\n", None).unwrap();
        until(&seen_events, |e| output(e, info.id).contains("first-2"));
        assert!(!terms.buffer(info.id).unwrap().screen, "all of it is still kept");
        terms
            .write(info.id, "i=0; while [ $i -lt 300 ]; do echo row-$i; i=$((i+1)); done; echo done-$((40+2))\n", None)
            .unwrap();
        until(&seen_events, |e| output(e, info.id).contains("done-42"));
        let buf = terms.buffer(info.id).unwrap();
        assert!(buf.screen);
        let drawn = base64::engine::general_purpose::STANDARD.decode(&buf.data).unwrap();
        let (above, shown, _, _) = seen(&drawn, Size { cols: 80, rows: 24 });
        assert!(shown.iter().any(|l| l == "done-42") && shown.iter().any(|l| l == "row-299"), "{shown:?}");
        // The lines above come too, as many as the screen keeps (100 for this little output).
        assert_eq!(above.len(), 100);
        assert!(above.iter().any(|l| l == "row-200") && !above.iter().any(|l| l == "row-0"), "{above:?}");
        terms.close(info.id).unwrap();
    }

    #[test]
    fn typing_is_sent_in_the_terminals_character_set() {
        assert_eq!(&*encode("héllo", None), "héllo".as_bytes());
        assert_eq!(&*encode("héllo", Some("bogus")), "héllo".as_bytes());
        assert_eq!(&*encode("héllo €", Some("windows-1252")), b"h\xe9llo \x80");
        assert_eq!(&*encode("ß→", Some("iso-8859-15")), b"\xdf?");
        assert_eq!(&*encode("日本", Some("shift_jis")), b"\x93\xfa\x96\x7b");
        assert_eq!(&*encode("ls -la\r", Some("koi8-r")), b"ls -la\r");
    }

    #[test]
    fn the_kept_output_follows_the_scrollback_setting() {
        assert_eq!(kept_bytes(100), 1 << 20);
        assert_eq!(kept_bytes(50_000), 8_000_000);
        assert_eq!(kept_bytes(u32::MAX), 16 << 20);
    }
}
