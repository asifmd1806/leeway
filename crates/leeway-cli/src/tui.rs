//! The full-screen terminal interface: the conversation above, a status line, and the message box below. The agent
//! runs on its own thread; its events come back over a channel, so the screen stays live while it works.
//!
//! Keys: Enter sends, Ctrl-J or Alt-Enter adds a line, Esc interrupts the current step, Ctrl-C interrupts (or clears
//! the box, or quits when it's empty), Ctrl-D quits, PageUp/PageDown scroll, Up/Down recall earlier messages.
//!
//! With Settings > Session > Prompt suggestions on (the same setting as the desktop app's), a likely next message shows
//! greyed out in the empty box after each reply; Tab puts it in the box to send or edit.

use leeway_core::{Agent, Event, RunStatus};
use ratatui::crossterm::event::{self, Event as TermEvent, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::crossterm::{execute, terminal};
use ratatui::layout::{Constraint, Layout, Position};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph};
use ratatui::Frame;
use serde_json::Value;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::time::Duration;
use unicode_width::UnicodeWidthChar;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    User,
    Assistant,
    Thinking,
    Tool,
    Output,
    Failed,
    Info,
    Error,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub kind: Kind,
    pub text: String,
    /// Still streaming.
    pub open: bool,
}

/// Work for the agent's thread.
pub enum Job {
    Submit(String),
    Undo,
    Compact,
}

/// What the agent's thread sends back.
pub enum Msg {
    Agent(Event),
    Info(String),
    Error(String),
    /// A job finished; carries the status line.
    Idle(String),
    /// A likely next message, with the status line counting its cost.
    Suggestion(String, String),
}

/// What a key press asks for.
#[derive(Debug, PartialEq)]
pub enum Action {
    None,
    Run(String),
    Interrupt,
    Quit,
}

pub struct App {
    pub entries: Vec<Entry>,
    pub input: String,
    /// Cursor position in the input, in chars.
    pub cursor: usize,
    pub busy: bool,
    /// Lines scrolled up from the bottom.
    pub scroll: usize,
    pub title: String,
    pub status: String,
    /// A likely next message, shown greyed out while the box is empty (Tab uses it).
    pub suggestion: Option<String>,
    history: Vec<String>,
    recall: Option<usize>,
    tick: usize,
}

pub fn tool_label(name: &str, args: &Value) -> String {
    let what = args.get("description").and_then(Value::as_str).or_else(|| args.get("command").and_then(Value::as_str));
    match what {
        Some(w) if name == "bash" => w.to_string(),
        Some(w) => format!("{name}: {w}"),
        None => name.to_string(),
    }
}

/// The first and last lines of a long tool output.
pub fn clip_output(output: &str) -> String {
    let lines: Vec<&str> = output.lines().collect();
    let cut = |l: &&str| l.chars().take(300).collect::<String>();
    if lines.len() > 8 {
        let mut v: Vec<String> = lines[..4].iter().map(cut).collect();
        v.push(format!("… {} more lines", lines.len() - 6));
        v.extend(lines[lines.len() - 2..].iter().map(cut));
        v.join("\n")
    } else {
        lines.iter().map(cut).collect::<Vec<_>>().join("\n")
    }
}

/// Break `text` into lines no wider than `width` columns, at spaces where it can.
pub fn wrap(text: &str, width: usize) -> Vec<String> {
    let width = width.max(4);
    let mut out = vec![];
    for raw in text.split('\n') {
        let mut line = String::new();
        let mut w = 0;
        let mut last_space: Option<(usize, usize)> = None; // (byte index in line, width up to it)
        for ch in raw.chars() {
            let ch = if ch == '\t' { ' ' } else { ch };
            let cw = ch.width().unwrap_or(0);
            if w + cw > width && ch == ' ' {
                // Break at this space and drop it.
                out.push(std::mem::take(&mut line));
                w = 0;
                last_space = None;
                continue;
            }
            if w + cw > width {
                match last_space {
                    Some((i, wi)) if wi > 0 => {
                        let rest = line[i + 1..].to_string();
                        line.truncate(i);
                        out.push(std::mem::take(&mut line));
                        w -= wi + 1;
                        line = rest;
                    }
                    _ => {
                        out.push(std::mem::take(&mut line));
                        w = 0;
                    }
                }
                last_space = None;
            }
            if ch == ' ' {
                last_space = Some((line.len(), w));
            }
            line.push(ch);
            w += cw;
        }
        out.push(line);
    }
    out
}

fn style(kind: Kind) -> (Style, &'static str) {
    let s = Style::default();
    match kind {
        Kind::User => (s.fg(Color::Cyan).add_modifier(Modifier::BOLD), "› "),
        Kind::Assistant => (s, "  "),
        Kind::Thinking => (s.add_modifier(Modifier::DIM | Modifier::ITALIC), "  "),
        Kind::Tool => (s.fg(Color::Yellow), "• "),
        Kind::Output => (s.add_modifier(Modifier::DIM), "  │ "),
        Kind::Failed => (s.fg(Color::Red), "  │ "),
        Kind::Info => (s.fg(Color::Blue).add_modifier(Modifier::DIM), "  "),
        Kind::Error => (s.fg(Color::Red).add_modifier(Modifier::BOLD), "! "),
    }
}

impl App {
    pub fn new(title: String, status: String) -> App {
        App {
            entries: vec![],
            input: String::new(),
            cursor: 0,
            busy: false,
            scroll: 0,
            title,
            status,
            suggestion: None,
            history: vec![],
            recall: None,
            tick: 0,
        }
    }

    pub fn push(&mut self, kind: Kind, text: impl Into<String>) {
        self.close();
        self.entries.push(Entry { kind, text: text.into(), open: false });
    }

    fn close(&mut self) {
        for e in self.entries.iter_mut().rev().take(2) {
            e.open = false;
        }
    }

    fn stream_into(&mut self, kind: Kind, text: &str) {
        match self.entries.last_mut() {
            Some(e) if e.open && e.kind == kind => e.text.push_str(text),
            _ => {
                self.close();
                self.entries.push(Entry { kind, text: text.to_string(), open: true });
            }
        }
    }

    pub fn on_msg(&mut self, m: Msg) {
        match m {
            Msg::Agent(ev) => self.on_event(&ev),
            Msg::Info(t) => self.push(Kind::Info, t),
            Msg::Error(t) => self.push(Kind::Error, t),
            Msg::Idle(status) => {
                self.close();
                self.busy = false;
                self.status = status;
            }
            // One that arrives after the next message went out is about a turn that is over.
            Msg::Suggestion(text, status) => {
                self.status = status;
                if !self.busy {
                    self.suggestion = Some(text);
                }
            }
        }
    }

    pub fn on_event(&mut self, ev: &Event) {
        match ev {
            Event::Delta { text, reasoning: true } => self.stream_into(Kind::Thinking, text),
            Event::Delta { text, reasoning: false } => self.stream_into(Kind::Assistant, text),
            Event::Assistant { text } => {
                let streamed = self.entries.last().is_some_and(|e| e.open && e.kind == Kind::Assistant);
                if streamed {
                    if let Some(e) = self.entries.last_mut() {
                        e.text = text.clone();
                    }
                    self.close();
                } else if !text.trim().is_empty() {
                    self.push(Kind::Assistant, text.clone());
                }
            }
            Event::ToolStart { name, args, .. } => self.push(Kind::Tool, tool_label(name, args)),
            Event::ToolEnd { ok, output, .. } => {
                let shown = clip_output(output);
                if !shown.trim().is_empty() {
                    self.push(if *ok { Kind::Output } else { Kind::Failed }, shown);
                }
            }
            Event::Retry { reason, wait_s, attempt } => {
                // The pieces streamed so far are void.
                while self.entries.last().is_some_and(|e| e.open) {
                    self.entries.pop();
                }
                self.push(Kind::Info, format!("retry {attempt} in {wait_s:.1}s: {reason}"));
            }
            Event::TranscriptEdit { before, after, .. } => {
                self.push(Kind::Info, format!("the model edited its context: {before} -> {after} items"))
            }
            Event::Hook { messages, .. } => {
                for m in messages {
                    self.push(Kind::Info, m.clone());
                }
            }
            Event::HookStatus { text: Some(text) } => self.push(Kind::Info, text.clone()),
            Event::HookStatus { text: None } => {}
            Event::Worktree { workdir, branch, .. } => {
                self.push(Kind::Info, format!("Working in the worktree {} on branch {branch}", workdir.display()))
            }
            // Kept files aren't shown in the chat.
            Event::Artifacts { .. }
            | Event::Note { .. }
            | Event::ModelCall { .. }
            | Event::Spend { .. }
            | Event::Report { .. }
            | Event::Plan { .. } => {}
        }
    }

    fn insert(&mut self, ch: char) {
        let at = self.input.char_indices().nth(self.cursor).map(|(i, _)| i).unwrap_or(self.input.len());
        self.input.insert(at, ch);
        self.cursor += 1;
    }

    fn set_input(&mut self, s: String) {
        self.cursor = s.chars().count();
        self.input = s;
    }

    pub fn on_key(&mut self, k: KeyEvent) -> Action {
        if k.kind == KeyEventKind::Release {
            return Action::None;
        }
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let alt = k.modifiers.contains(KeyModifiers::ALT);
        match k.code {
            KeyCode::Char('c') if ctrl => {
                if self.busy {
                    return Action::Interrupt;
                }
                if !self.input.is_empty() {
                    self.set_input(String::new());
                    return Action::None;
                }
                return Action::Quit;
            }
            KeyCode::Char('d') if ctrl && self.input.is_empty() => return Action::Quit,
            KeyCode::Esc if self.busy => return Action::Interrupt,
            KeyCode::Tab if self.input.is_empty() && self.suggestion.is_some() => {
                let s = self.suggestion.take().unwrap_or_default();
                self.set_input(s);
            }
            KeyCode::Char('j') if ctrl => self.insert('\n'),
            KeyCode::Enter if alt || k.modifiers.contains(KeyModifiers::SHIFT) => self.insert('\n'),
            KeyCode::Enter => {
                let text = self.input.trim().to_string();
                if text.is_empty() || self.busy {
                    return Action::None;
                }
                self.history.push(text.clone());
                self.recall = None;
                self.suggestion = None;
                self.set_input(String::new());
                self.scroll = 0;
                return Action::Run(text);
            }
            KeyCode::Char('a') if ctrl => self.cursor = 0,
            KeyCode::Char('e') if ctrl => self.cursor = self.input.chars().count(),
            KeyCode::Char('u') if ctrl => self.set_input(String::new()),
            KeyCode::Char(ch) if !ctrl => self.insert(ch),
            KeyCode::Backspace if self.cursor > 0 => {
                self.cursor -= 1;
                if let Some((i, _)) = self.input.char_indices().nth(self.cursor) {
                    self.input.remove(i);
                }
            }
            KeyCode::Delete => {
                if let Some((i, _)) = self.input.char_indices().nth(self.cursor) {
                    self.input.remove(i);
                }
            }
            KeyCode::Left => self.cursor = self.cursor.saturating_sub(1),
            KeyCode::Right => self.cursor = (self.cursor + 1).min(self.input.chars().count()),
            KeyCode::Home => self.cursor = 0,
            KeyCode::End => self.cursor = self.input.chars().count(),
            KeyCode::Up if !self.history.is_empty() && (self.input.is_empty() || self.recall.is_some()) => {
                let i = self.recall.map(|i| i.saturating_sub(1)).unwrap_or(self.history.len() - 1);
                self.recall = Some(i);
                self.set_input(self.history[i].clone());
            }
            KeyCode::Down if self.recall.is_some() => {
                let i = self.recall.unwrap_or(0) + 1;
                if i < self.history.len() {
                    self.recall = Some(i);
                    self.set_input(self.history[i].clone());
                } else {
                    self.recall = None;
                    self.set_input(String::new());
                }
            }
            KeyCode::PageUp => self.scroll += 10,
            KeyCode::PageDown => self.scroll = self.scroll.saturating_sub(10),
            _ => {}
        }
        Action::None
    }

    /// The conversation as screen lines for a given width.
    pub fn lines(&self, width: usize) -> Vec<Line<'static>> {
        let mut out: Vec<Line<'static>> = vec![];
        for (i, e) in self.entries.iter().enumerate() {
            let (st, lead) = style(e.kind);
            let lead_w = lead.chars().count();
            if i > 0
                && matches!(e.kind, Kind::User | Kind::Assistant | Kind::Tool | Kind::Error | Kind::Info)
                && !(e.kind == Kind::Assistant && self.entries[i - 1].kind == Kind::Thinking)
            {
                out.push(Line::default());
            }
            let pad = if lead == "• " || lead == "› " || lead == "! " { "  " } else { lead };
            for (n, l) in wrap(e.text.trim_end_matches('\n'), width.saturating_sub(lead_w)).into_iter().enumerate() {
                let first = if n == 0 { lead } else { pad };
                out.push(Line::from(vec![Span::styled(first.to_string(), st), Span::styled(l, st)]));
            }
        }
        out
    }

    pub fn draw(&mut self, f: &mut Frame) {
        let area = f.area();
        let input_lines = wrap(&self.input, area.width.saturating_sub(4) as usize).len().clamp(1, 6) as u16;
        let [top, bar, bottom] =
            Layout::vertical([Constraint::Min(1), Constraint::Length(1), Constraint::Length(input_lines + 2)])
                .areas(area);

        let lines = self.lines(top.width as usize);
        let h = top.height as usize;
        let max_scroll = lines.len().saturating_sub(h);
        self.scroll = self.scroll.min(max_scroll);
        let start = lines.len().saturating_sub(h + self.scroll);
        let shown: Vec<Line> = lines.into_iter().skip(start).take(h).collect();
        f.render_widget(Paragraph::new(shown), top);

        self.tick = self.tick.wrapping_add(1);
        let spin = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"][self.tick / 2 % 10];
        let state = if self.busy { format!(" {spin} working (Esc interrupts) ") } else { " ".into() };
        let more = if self.scroll > 0 { format!(" ↑{} ", self.scroll) } else { String::new() };
        let bar_text = format!("{state}{} {}{more}", self.title, self.status.trim_start_matches("[harness] "));
        f.render_widget(Paragraph::new(bar_text).style(Style::default().add_modifier(Modifier::REVERSED)), bar);

        let suggested = self.suggestion.as_deref().filter(|_| self.input.is_empty() && !self.busy);
        let hint = if self.busy {
            " Message (sent when this step ends: Esc to interrupt) "
        } else if suggested.is_some() {
            " Message (Tab uses the suggestion, Enter sends, /help) "
        } else {
            " Message (Enter sends, Ctrl-J new line, /help) "
        };
        let block = Block::default().borders(Borders::ALL).title(hint);
        let inner_w = bottom.width.saturating_sub(2) as usize;
        let wrapped = wrap(&self.input, inner_w.saturating_sub(2));
        let skip = wrapped.len().saturating_sub(input_lines as usize);
        let text: Vec<Line> = match suggested {
            // Greyed out on the first line only, cut to fit, so the box keeps its size.
            Some(s) => {
                let first = wrap(s.lines().next().unwrap_or(""), inner_w.saturating_sub(2))
                    .into_iter()
                    .next()
                    .unwrap_or_default();
                vec![Line::from(Span::styled(first, Style::default().fg(Color::DarkGray)))]
            }
            None => wrapped.iter().skip(skip).map(|l| Line::from(l.clone())).collect(),
        };
        f.render_widget(Paragraph::new(text).block(block), bottom);

        // Put the cursor where the next character goes.
        let before: String = self.input.chars().take(self.cursor).collect();
        let w = wrap(&before, inner_w.saturating_sub(2));
        let row = (w.len() - 1).saturating_sub(skip) as u16;
        let col = w.last().map(|l| l.chars().map(|c| c.width().unwrap_or(0)).sum::<usize>()).unwrap_or(0) as u16;
        f.set_cursor_position(Position::new(
            bottom.x + 1 + col.min(bottom.width.saturating_sub(3)),
            bottom.y + 1 + row,
        ));
    }
}

/// The prompt-suggestion setting (the desktop app's Settings > Session), read again after each turn so a change there
/// applies here too.
fn suggestions_on() -> bool {
    leeway_app::settings::DesktopSettings::load(&leeway_core::config::home()).normalized().session.suggestions
}

pub const HELP: &str = "/status   tokens, cost and time so far\n/context  where the editable transcript is\n/undo     take back your last message and the file changes after it\n/compact  replace older turns with a summary\n/fork     go on in a copy of this session; the original stays as it is\n/fork N   the same, keeping only your first N messages and their replies\n/clear    clear the screen (the conversation is kept)\n/exit     quit\nKeys: Enter sends, Ctrl-J new line, Tab uses a suggestion, Esc interrupts, PageUp/PageDown scroll, Up recalls, Ctrl-D quits.";

/// Run the agent's jobs on this thread until the screen goes away.
fn worker(mut agent: Agent, jobs: Receiver<Job>, out: Sender<Msg>) {
    let tx = out.clone();
    agent.set_observer(move |ev| {
        let _ = tx.send(Msg::Agent(ev.clone()));
    });
    let status = |a: &Agent| a.meta.meter.status_line(a.context_limit(), a.meta.meter.elapsed_s);
    for job in jobs {
        let mut replied = false;
        let msg = match job {
            Job::Submit(text) => match agent.submit(&text, vec![]) {
                Ok((RunStatus::Replied, _)) => {
                    replied = true;
                    None
                }
                Ok((RunStatus::Interrupted, _)) => Some(Msg::Info("interrupted".into())),
                Ok((other, summary)) => Some(Msg::Error(format!("[{}] {summary}", other.as_str()))),
                Err(e) => Some(Msg::Error(format!("{e:#}"))),
            },
            Job::Undo => Some(match agent.undo() {
                Ok(Some(u)) => {
                    let files = match (&u.files, &u.files_note) {
                        (Some(f), _) if f.is_empty() => "; no files had changed".to_string(),
                        (Some(f), _) => format!("; {} file(s) restored", f.len()),
                        (None, Some(n)) => format!("; {n}"),
                        (None, None) => String::new(),
                    };
                    Msg::Info(format!("undone: {:?}{files}", u.text.chars().take(80).collect::<String>()))
                }
                Ok(None) => Msg::Info("nothing to undo".into()),
                Err(e) => Msg::Error(format!("undo failed: {e:#}")),
            }),
            Job::Compact => Some(match agent.compact() {
                Ok(Some((b, a))) => Msg::Info(format!("compacted: {b} -> {a} items")),
                Ok(None) => Msg::Info("nothing to compact yet".into()),
                Err(e) => Msg::Error(format!("{e:#}")),
            }),
        };
        if let Some(m) = msg {
            let _ = out.send(m);
        }
        let _ = out.send(Msg::Idle(status(&agent)));
        // The box is free while the guess is made; a failure only skips it.
        if replied && suggestions_on() {
            if let Ok(Some(text)) = agent.suggest_next() {
                let _ = out.send(Msg::Suggestion(text, status(&agent)));
            }
        }
    }
}

fn restore() {
    let _ = terminal::disable_raw_mode();
    let _ = execute!(std::io::stdout(), event::DisableBracketedPaste, terminal::LeaveAlternateScreen);
}

/// Run the full-screen interface until the person quits, or forks the session (the caller then opens the fork).
/// `draft` starts in the message box.
pub fn run(agent: Agent, draft: Option<String>) -> anyhow::Result<crate::Next> {
    let title = format!("{} on {}", agent.config.model, agent.config.provider);
    let status = agent.meta.meter.status_line(agent.context_limit(), agent.meta.meter.elapsed_s);
    let session = agent.meta.session_id.clone();
    let transcript = agent.session.transcript_path();
    let this = agent.session.clone();
    let forked = crate::forked_note(&agent);
    let workdir = agent.workdir().display().to_string();
    let cancel: Arc<AtomicBool> = agent.cancel_handle();
    let mut app = App::new(title, status);
    // Show what an earlier run of this session said.
    for it in &agent.items {
        match it {
            leeway_core::Item::User { .. } => {
                let t = it.text();
                let shown = t.rsplit_once("</context>\n\n").map(|(_, t)| t.to_string()).unwrap_or(t);
                app.push(Kind::User, shown);
            }
            leeway_core::Item::Assistant { text } if !text.trim().is_empty() => app.push(Kind::Assistant, text.clone()),
            _ => {}
        }
    }
    app.push(
        Kind::Info,
        format!("leeway {} | session {session} | {workdir}\n/help for commands", leeway_core::VERSION),
    );
    if let Some(note) = forked {
        app.push(Kind::Info, note);
    }
    if let Some(text) = draft {
        app.push(Kind::Info, "The fork ends before this message; it is in the box to change and send.");
        app.cursor = text.chars().count();
        app.input = text;
    }

    let (job_tx, job_rx) = mpsc::channel::<Job>();
    let (msg_tx, msg_rx) = mpsc::channel::<Msg>();
    let worker_thread = std::thread::spawn(move || worker(agent, job_rx, msg_tx));

    let prev_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        restore();
        prev_hook(info);
    }));
    terminal::enable_raw_mode()?;
    execute!(std::io::stdout(), terminal::EnterAlternateScreen, event::EnableBracketedPaste)?;
    let mut term = ratatui::Terminal::new(ratatui::backend::CrosstermBackend::new(std::io::stdout()))?;

    let result = (|| -> anyhow::Result<crate::Next> {
        loop {
            while let Ok(m) = msg_rx.try_recv() {
                app.on_msg(m);
            }
            term.draw(|f| app.draw(f))?;
            if !event::poll(Duration::from_millis(50))? {
                continue;
            }
            match event::read()? {
                TermEvent::Key(k) => match app.on_key(k) {
                    Action::Quit => return Ok(crate::Next::Quit(0)),
                    Action::Interrupt => {
                        cancel.store(true, Ordering::SeqCst);
                        app.push(Kind::Info, "interrupting: the current step stops");
                    }
                    Action::Run(text) if crate::fork_command(&text).is_some() => {
                        match crate::fork_command(&text)
                            .unwrap_or(Ok(None))
                            .map_err(anyhow::Error::msg)
                            .and_then(|k| crate::fork(&this, k))
                        {
                            Ok((f, next)) => return Ok(crate::Next::Open(f, next)),
                            Err(e) => app.push(Kind::Failed, format!("fork failed: {e:#}")),
                        }
                    }
                    Action::Run(text) => match text.as_str() {
                        "/exit" | "/quit" => return Ok(crate::Next::Quit(0)),
                        "/help" => app.push(Kind::Info, HELP),
                        "/status" => app.push(Kind::Info, app.status.trim_start_matches("[harness] ").to_string()),
                        "/context" => app.push(Kind::Info, transcript.display().to_string()),
                        "/clear" => app.entries.clear(),
                        "/undo" | "/compact" => {
                            app.busy = true;
                            let _ = job_tx.send(if text == "/undo" { Job::Undo } else { Job::Compact });
                        }
                        _ => {
                            app.push(Kind::User, text.clone());
                            app.busy = true;
                            let _ = job_tx.send(Job::Submit(text));
                        }
                    },
                    Action::None => {}
                },
                TermEvent::Paste(s) => {
                    for ch in s.chars() {
                        app.on_key(KeyEvent::new(
                            if ch == '\n' { KeyCode::Char('j') } else { KeyCode::Char(ch) },
                            if ch == '\n' { KeyModifiers::CONTROL } else { KeyModifiers::NONE },
                        ));
                    }
                }
                _ => {}
            }
        }
    })();
    restore();
    let _ = std::panic::take_hook();
    // Stop any step still running, then let the agent's thread save and finish.
    cancel.store(true, Ordering::SeqCst);
    drop(job_tx);
    let _ = worker_thread.join();
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    #[test]
    fn wraps_at_spaces_and_long_words() {
        assert_eq!(wrap("hello world again", 11), vec!["hello world", "again"]);
        assert_eq!(wrap("abcdefghij", 4), vec!["abcd", "efgh", "ij"]);
        assert_eq!(wrap("a\n\nb", 10), vec!["a", "", "b"]);
        assert_eq!(wrap("日本語テキスト", 6), vec!["日本語", "テキス", "ト"]);
    }

    #[test]
    fn streaming_then_the_whole_reply() {
        let mut app = App::new("m".into(), "s".into());
        app.on_event(&Event::Delta { text: "thinking".into(), reasoning: true });
        app.on_event(&Event::Delta { text: "Hel".into(), reasoning: false });
        app.on_event(&Event::Delta { text: "lo".into(), reasoning: false });
        app.on_event(&Event::Assistant { text: "Hello".into() });
        assert_eq!(app.entries.len(), 2);
        assert_eq!(
            (app.entries[1].kind, app.entries[1].text.as_str(), app.entries[1].open),
            (Kind::Assistant, "Hello", false)
        );
        app.on_event(&Event::Delta { text: "void".into(), reasoning: false });
        app.on_event(&Event::Retry { reason: "overloaded".into(), wait_s: 1.0, attempt: 1 });
        assert_eq!(app.entries.last().unwrap().kind, Kind::Info);
        assert!(!app.entries.iter().any(|e| e.text == "void"));
        app.on_event(&Event::ToolStart {
            call_id: "test".into(),
            name: "bash".into(),
            args: serde_json::json!({"command": "ls"}),
            output_path: "x".into(),
        });
        app.on_event(&Event::ToolEnd {
            call_id: "test".into(),
            name: "bash".into(),
            ok: false,
            output: "boom".into(),
            outcome: leeway_core::item::ToolStatus::Failed,
            duration_s: None,
        });
        assert_eq!(app.entries[app.entries.len() - 2].text, "ls");
        assert_eq!(app.entries.last().unwrap().kind, Kind::Failed);
    }

    #[test]
    fn keys_edit_send_and_interrupt() {
        let mut app = App::new("m".into(), "s".into());
        for c in "hi".chars() {
            app.on_key(key(KeyCode::Char(c)));
        }
        app.on_key(key(KeyCode::Left));
        app.on_key(key(KeyCode::Char('!')));
        assert_eq!(app.input, "h!i");
        assert_eq!(app.on_key(key(KeyCode::Enter)), Action::Run("h!i".into()));
        assert_eq!(app.input, "");
        app.on_key(key(KeyCode::Up));
        assert_eq!(app.input, "h!i");
        app.busy = true;
        assert_eq!(app.on_key(key(KeyCode::Esc)), Action::Interrupt);
        assert_eq!(app.on_key(key(KeyCode::Enter)), Action::None, "nothing is sent while a step runs");
        app.busy = false;
        assert_eq!(app.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)), Action::None);
        assert_eq!(app.input, "");
        assert_eq!(app.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)), Action::Quit);
    }

    fn screen(app: &mut App) -> String {
        let mut t = ratatui::Terminal::new(TestBackend::new(60, 12)).unwrap();
        t.draw(|f| app.draw(f)).unwrap();
        t.backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect::<Vec<_>>()
            .chunks(60)
            .map(|r| r.concat() + "\n")
            .collect()
    }

    #[test]
    fn a_suggestion_shows_in_the_empty_box_and_tab_uses_it() {
        let mut app = App::new("m".into(), "s".into());
        app.on_msg(Msg::Suggestion("Run the tests".into(), "s2".into()));
        assert_eq!(app.status, "s2");
        let s = screen(&mut app);
        assert!(s.contains("│Run the tests"), "{s}");
        assert!(s.contains("Tab uses the suggestion"), "{s}");
        app.on_key(key(KeyCode::Tab));
        assert_eq!((app.input.as_str(), app.cursor, app.suggestion.is_none()), ("Run the tests", 13, true));
        app.on_key(key(KeyCode::Char('!')));
        assert_eq!(app.on_key(key(KeyCode::Enter)), Action::Run("Run the tests!".into()));
        // Typing hides it; sending drops it; one that comes in while a step runs is stale.
        app.suggestion = Some("Commit".into());
        app.on_key(key(KeyCode::Char('x')));
        assert!(!screen(&mut app).contains("Commit"));
        app.on_key(key(KeyCode::Enter));
        assert!(app.suggestion.is_none());
        app.busy = true;
        app.on_msg(Msg::Suggestion("Late".into(), "s3".into()));
        assert!(app.suggestion.is_none());
    }

    #[test]
    fn draws_the_conversation_bar_and_box() {
        let mut app = App::new("gpt on openai".into(), "[harness] turn 1".into());
        app.push(Kind::User, "list the files");
        app.on_event(&Event::ToolStart {
            call_id: "test".into(),
            name: "bash".into(),
            args: serde_json::json!({"command": "ls"}),
            output_path: "x".into(),
        });
        app.on_event(&Event::Assistant { text: "Two files.".into() });
        app.input = "next".into();
        app.cursor = 4;
        let mut t = ratatui::Terminal::new(TestBackend::new(40, 12)).unwrap();
        t.draw(|f| app.draw(f)).unwrap();
        let screen: String = t
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect::<Vec<_>>()
            .chunks(40)
            .map(|r| r.concat() + "\n")
            .collect();
        assert!(screen.contains("› list the files"), "{screen}");
        assert!(screen.contains("• ls"), "{screen}");
        assert!(screen.contains("Two files."), "{screen}");
        assert!(screen.contains("gpt on openai turn 1"), "{screen}");
        assert!(screen.contains("│next"), "{screen}");
    }
}
