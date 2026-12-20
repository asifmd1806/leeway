//! Server-sent events: POST a JSON body and read the `text/event-stream` answer event by event.
//!
//! The request runs on its own thread, so the caller notices an interruption within a tenth of a second even while
//! the server is silent; an interrupted call returns [`ProviderError::Cancelled`] and the thread is left to finish
//! on its own.

use crate::http;
use leeway_core::provider::{ProviderError, StreamSink};
use serde_json::Value;
use std::io::{BufRead, BufReader};
use std::sync::mpsc;
use std::time::Duration;

/// One server-sent event.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SseEvent {
    pub event: String,
    pub data: String,
}

enum Msg {
    Line(Vec<u8>),
    Fail(ProviderError),
    End,
}

/// Splits a byte stream into events. Feed it lines (with or without the line ending).
#[derive(Default)]
pub struct Parser {
    event: String,
    data: Vec<String>,
}

impl Parser {
    /// Take one line; returns an event when the line ends one.
    pub fn line(&mut self, raw: &[u8]) -> Option<SseEvent> {
        let line = String::from_utf8_lossy(raw);
        let line = line.trim_end_matches(['\r', '\n']);
        if line.is_empty() {
            return self.flush();
        }
        if line.starts_with(':') {
            return None;
        }
        let (field, value) = match line.split_once(':') {
            Some((f, v)) => (f, v.strip_prefix(' ').unwrap_or(v)),
            None => (line, ""),
        };
        match field {
            "event" => self.event = value.to_string(),
            "data" => self.data.push(value.to_string()),
            _ => {}
        }
        None
    }

    /// The event in progress, at the end of the stream.
    pub fn flush(&mut self) -> Option<SseEvent> {
        if self.data.is_empty() && self.event.is_empty() {
            return None;
        }
        let ev = SseEvent { event: std::mem::take(&mut self.event), data: self.data.join("\n") };
        self.data.clear();
        Some(ev)
    }
}

/// What the event handler wants next.
pub enum Flow {
    Continue,
    /// The response is complete; stop reading.
    Done,
}

/// POST `body` to `url` and hand every event to `on_event` until it returns [`Flow::Done`] or the stream ends.
/// Returns whether `on_event` said done (false: the stream ended first).
pub fn post_stream(
    url: &str,
    headers: &[(&str, String)],
    body: &Value,
    timeout_s: u64,
    sink: &mut StreamSink<'_>,
    mut on_event: impl FnMut(&SseEvent, &mut StreamSink<'_>) -> Result<Flow, ProviderError>,
) -> Result<bool, ProviderError> {
    let (tx, rx) = mpsc::channel::<Msg>();
    let url_owned = url.to_string();
    let headers: Vec<(String, String)> = headers.iter().map(|(k, v)| (k.to_string(), v.clone())).collect();
    let body = body.clone();
    std::thread::spawn(move || {
        let agent = http::agent_for(&url_owned, None, Some(timeout_s));
        let mut req = agent.post(&url_owned).set("Content-Type", "application/json").set("Accept", "text/event-stream");
        for (k, v) in &headers {
            req = req.set(k, v);
        }
        let resp = match req.send_json(body) {
            Ok(r) => r,
            Err(e) => {
                let _ = tx.send(Msg::Fail(http::map_error(e)));
                return;
            }
        };
        let mut reader = BufReader::new(resp.into_reader());
        loop {
            let mut buf = Vec::new();
            match reader.read_until(b'\n', &mut buf) {
                Ok(0) => {
                    let _ = tx.send(Msg::End);
                    return;
                }
                Ok(_) => {
                    if tx.send(Msg::Line(buf)).is_err() {
                        return; // the caller stopped listening
                    }
                }
                Err(e) => {
                    let _ = tx.send(Msg::Fail(ProviderError::Network(format!("reading the stream: {e}"))));
                    return;
                }
            }
        }
    });
    let mut parser = Parser::default();
    loop {
        if sink.cancelled() {
            return Err(ProviderError::Cancelled);
        }
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(Msg::Line(l)) => {
                if let Some(ev) = parser.line(&l) {
                    if let Flow::Done = on_event(&ev, sink)? {
                        return Ok(true);
                    }
                }
            }
            Ok(Msg::End) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                if let Some(ev) = parser.flush() {
                    if let Flow::Done = on_event(&ev, sink)? {
                        return Ok(true);
                    }
                }
                return Ok(false);
            }
            Ok(Msg::Fail(e)) => return Err(e),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
}

/// The error a stream reports in an event: rate limits and overloads are retryable, the rest is not.
pub fn stream_error(kind: &str, message: &str) -> ProviderError {
    let k = kind.to_lowercase();
    let body = format!("{kind}: {message}");
    if k.contains("rate_limit") || k == "too_many_requests" {
        ProviderError::Http { status: 429, body, retry_after: None }
    } else if k.contains("overloaded") {
        ProviderError::Http { status: 529, body, retry_after: None }
    } else if k.contains("server_error") || k == "api_error" || k.contains("internal") || k.contains("timeout") {
        ProviderError::Http { status: 500, body, retry_after: None }
    } else if k.contains("context_length") || k.contains("invalid_request") {
        ProviderError::Http { status: 400, body, retry_after: None }
    } else {
        ProviderError::Other(format!("the API reported an error during the stream: {body}"))
    }
}

/// Parse an event's data as JSON.
pub fn json(ev: &SseEvent) -> Result<Value, ProviderError> {
    serde_json::from_str(&ev.data).map_err(|e| {
        let short: String = ev.data.chars().take(300).collect();
        ProviderError::Other(format!("the stream sent an event that could not be parsed ({e}): {short}"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_events() {
        let mut p = Parser::default();
        let mut out = vec![];
        for l in
            ["event: a\n", "data: {\"x\":1}\r\n", "\n", ": comment\n", "data: one\n", "data: two\n", "\n", "data:3\n"]
        {
            out.extend(p.line(l.as_bytes()));
        }
        out.extend(p.flush());
        assert_eq!(out.len(), 3);
        assert_eq!(out[0], SseEvent { event: "a".into(), data: "{\"x\":1}".into() });
        assert_eq!(out[1].data, "one\ntwo");
        assert_eq!(out[2].data, "3");
    }

    #[test]
    fn maps_errors() {
        assert!(stream_error("rate_limit_exceeded", "slow down").retryable());
        assert!(stream_error("overloaded_error", "busy").retryable());
        assert!(!stream_error("invalid_request_error", "bad").retryable());
        assert!(!stream_error("subscription_sharing_usage_limit_exceeded", "limit").retryable());
    }
}
