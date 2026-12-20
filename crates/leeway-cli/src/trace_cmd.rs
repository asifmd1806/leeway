//! `leeway trace export`: send a session's trace to a trace service over OTLP/HTTP with JSON. Traces are kept
//! while Settings > Session > Logs and telemetry has them on; nothing here prints them.

use clap::Subcommand;
use leeway_core::session::Session;
use leeway_core::trace;

#[derive(Subcommand, Debug)]
pub enum TraceCmd {
    /// Send a session's trace (its subagents included) to a trace service that takes OTLP over HTTP with JSON.
    /// Headers, such as the service's key, come from OTEL_EXPORTER_OTLP_TRACES_HEADERS or
    /// OTEL_EXPORTER_OTLP_HEADERS ("name=value,name=value").
    Export {
        /// The session (its id, or the start of it).
        session: String,
        /// The service's address, such as http://localhost:4318; /v1/traces is added unless it's there. Without
        /// it, OTEL_EXPORTER_OTLP_TRACES_ENDPOINT or OTEL_EXPORTER_OTLP_ENDPOINT.
        #[arg(long)]
        to: Option<String>,
    },
}

/// Spans sent in one request.
const BATCH: usize = 512;

pub fn run(cmd: &TraceCmd) -> anyhow::Result<i32> {
    match cmd {
        TraceCmd::Export { session, to } => {
            let s = Session::find(&Session::root(), session)?;
            let id = s.dir.file_name().unwrap_or_default().to_string_lossy().to_string();
            let file = s.log_dir().join(trace::FILE);
            if !file.is_file() {
                let why = if trace::enabled() {
                    "it ran before traces were on, or its trace is older than the days kept"
                } else {
                    "traces are off (Settings > Session > Logs and telemetry)"
                };
                anyhow::bail!("session {id} has no trace: {why}");
            }
            let env = |k: &str| std::env::var(k).ok().filter(|v| !v.trim().is_empty());
            let url = match to {
                Some(a) => trace::traces_url(a),
                None => match (env("OTEL_EXPORTER_OTLP_TRACES_ENDPOINT"), env("OTEL_EXPORTER_OTLP_ENDPOINT")) {
                    (Some(u), _) => u,
                    (None, Some(base)) => trace::traces_url(&base),
                    (None, None) => anyhow::bail!("say where to send it: --to ADDRESS, or OTEL_EXPORTER_OTLP_ENDPOINT"),
                },
            };
            let headers = trace::otlp_headers(
                &env("OTEL_EXPORTER_OTLP_TRACES_HEADERS")
                    .or_else(|| env("OTEL_EXPORTER_OTLP_HEADERS"))
                    .unwrap_or_default(),
            );
            let n = send(&trace::raw(&file), &url, &headers)?;
            println!("Sent {n} span{} of session {id} to {}.", if n == 1 { "" } else { "s" }, redact_url(&url));
            Ok(0)
        }
    }
}

/// POST the spans to `url` in batches; how many were sent.
fn send(spans: &[serde_json::Value], url: &str, headers: &[(String, String)]) -> anyhow::Result<usize> {
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        anyhow::bail!("{url}: the address starts with http:// or https://");
    }
    let agent = leeway_providers::http::agent_for(url, Some(60), None);
    let mut sent = 0;
    for chunk in spans.chunks(BATCH) {
        let mut req = agent.post(url).set("Content-Type", "application/json").set("User-Agent", "leeway");
        for (k, v) in headers {
            req = req.set(k, v);
        }
        req.send_string(&trace::otlp_body(chunk).to_string()).map_err(|e| match e {
            ureq::Error::Status(code, r) => {
                let text: String = r.into_string().unwrap_or_default().chars().take(300).collect();
                anyhow::anyhow!("{}: HTTP {code} {}", redact_url(url), leeway_core::trace::redact(text.trim()))
            }
            other => anyhow::anyhow!("{}: {other}", redact_url(url)),
        })?;
        sent += chunk.len();
    }
    Ok(sent)
}

/// The address without a user name or password in it, for messages.
fn redact_url(url: &str) -> String {
    match (url.find("://"), url.find('@')) {
        (Some(s), Some(at)) if at > s && !url[s + 3..at].contains('/') => {
            format!("{}{}", &url[..s + 3], &url[at + 1..])
        }
        _ => url.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};
    use std::io::{BufRead, BufReader, Read, Write};

    #[test]
    fn spans_go_out_in_batches_with_the_headers() {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1/traces", server.local_addr().unwrap());
        let got = std::thread::spawn(move || {
            let mut bodies = Vec::new();
            for _ in 0..2 {
                let (stream, _) = server.accept().unwrap();
                let mut r = BufReader::new(stream.try_clone().unwrap());
                let (mut len, mut auth) = (0, String::new());
                loop {
                    let mut line = String::new();
                    r.read_line(&mut line).unwrap();
                    let l = line.trim_end().to_ascii_lowercase();
                    if l.is_empty() {
                        break;
                    }
                    if let Some(v) = l.strip_prefix("content-length:") {
                        len = v.trim().parse().unwrap();
                    }
                    if l.starts_with("authorization:") {
                        auth = line.trim_end()[14..].trim().to_string();
                    }
                }
                let mut body = vec![0; len];
                r.read_exact(&mut body).unwrap();
                bodies.push((auth, serde_json::from_slice::<Value>(&body).unwrap()));
                let mut w = stream;
                w.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}").unwrap();
            }
            bodies
        });
        let spans: Vec<Value> =
            (0..BATCH + 3).map(|i| json!({"spanId": format!("{i:016x}"), "name": "chat m"})).collect();
        let n = send(&spans, &url, &[("Authorization".into(), "Bearer k1".into())]).unwrap();
        assert_eq!(n, BATCH + 3);
        let bodies = got.join().unwrap();
        assert_eq!(bodies[0].0, "Bearer k1");
        let count = |b: &Value| b["resourceSpans"][0]["scopeSpans"][0]["spans"].as_array().unwrap().len();
        assert_eq!((count(&bodies[0].1), count(&bodies[1].1)), (BATCH, 3));
        assert_eq!(bodies[0].1["resourceSpans"][0]["resource"]["attributes"][0]["key"], "service.name");
        assert!(send(&spans, "ftp://x", &[]).is_err());
        assert_eq!(redact_url("https://u:p@host/v1/traces"), "https://host/v1/traces");
        assert_eq!(redact_url("http://host/a@b"), "http://host/a@b");
    }
}
