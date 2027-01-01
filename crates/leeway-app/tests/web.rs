//! `leeway serve` end to end: the page, the token and host checks, and a session driven over HTTP with a scripted
//! model, its events read from the event stream.
#![allow(clippy::unwrap_used)]

use leeway_app::web::Server;
use leeway_app::{BaseRegistry, PluginInfo};
use leeway_core::plugin::Registry;
use leeway_core::provider::Provider;
use leeway_core::testing::{call, reply, ScriptedProvider};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn request(addr: SocketAddr, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> TcpStream {
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    let mut head = format!("{method} {path} HTTP/1.1\r\nContent-Length: {}\r\n", body.len());
    for (k, v) in headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    s.write_all(head.as_bytes()).unwrap();
    s.write_all(body.as_bytes()).unwrap();
    s
}

fn fetch(addr: SocketAddr, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> (u16, String) {
    let mut s = request(addr, method, path, headers, body);
    let mut raw = String::new();
    s.read_to_string(&mut raw).unwrap();
    let status = raw.split_whitespace().nth(1).unwrap().parse().unwrap();
    let body = raw.split_once("\r\n\r\n").map(|(_, b)| b.to_string()).unwrap_or_default();
    (status, body)
}

#[test]
fn serve_a_session_over_http() {
    let tmp = tempfile::tempdir().unwrap();
    std::env::set_var("LEEWAY_HOME", tmp.path().join("home"));
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();

    let model = ScriptedProvider::new(vec![
        call("c1", "bash", json!({"command": "echo hi > made.txt", "description": "make a file"})),
        // New sessions start in the Auto mode: the check finds the call isn't destructive, so it runs without asking.
        reply("SAFE: writes a file in the working folder"),
        reply("Made it."),
    ]);
    let registry: BaseRegistry = Arc::new(move |config, cwd, _| {
        let mut r = Registry::core(config, cwd);
        let m = model.clone();
        r.add_provider(
            "scripted",
            Arc::new(move |_: &leeway_core::Config| Ok(Box::new(m.clone()) as Box<dyn Provider>)),
        );
        Ok(r)
    });
    std::fs::create_dir_all(tmp.path().join("home")).unwrap();
    std::fs::write(tmp.path().join("home/config.json"), r#"{"provider":"scripted","model":"m"}"#).unwrap();

    let server =
        Server::bind(0, registry, vec![PluginInfo { name: "none".into(), description: String::new() }]).unwrap();
    let addr = server.addr();
    let token = server.token().to_string();
    assert!(server.url().contains(&format!("#token={token}")));
    std::thread::spawn(move || server.run());

    let host = format!("127.0.0.1:{}", addr.port());
    let ok = [("Host", host.as_str()), ("X-Leeway-Token", token.as_str()), ("Content-Type", "application/json")];

    // The page needs no token, but the API does; a foreign Host or Origin is refused.
    let (st, page) = fetch(addr, "GET", "/", &[("Host", &host)], "");
    assert_eq!(st, 200);
    assert!(page.contains("<title>Leeway</title>"));
    if leeway_app::web::UI_BUILT {
        // The built page loads its script and styles from /assets/, which are served with their types.
        assert!(page.contains("<div id=\"root\">"));
        let refs: Vec<&str> = page.split('"').filter(|p| p.starts_with("/assets/")).collect();
        assert!(refs.iter().any(|r| r.ends_with(".js")), "no script in the page");
        assert!(refs.iter().any(|r| r.ends_with(".css")), "no styles in the page");
        for r in refs {
            let mut raw = Vec::new();
            request(addr, "GET", r, &[("Host", &host)], "").read_to_end(&mut raw).unwrap();
            assert!(raw.starts_with(b"HTTP/1.1 200"), "{r}");
            let ctype = if r.ends_with(".js") { &b"text/javascript"[..] } else { &b"text/css"[..] };
            assert!(raw.windows(ctype.len()).any(|w| w == ctype), "{r}");
        }
    } else {
        assert!(page.contains("npm run build"));
    }
    assert_eq!(fetch(addr, "POST", "/api/get_app_info", &[("Host", &host)], "").0, 401);
    assert_eq!(fetch(addr, "POST", "/api/get_app_info", &[("Host", &host), ("X-Leeway-Token", "nope")], "").0, 401);
    assert_eq!(fetch(addr, "GET", "/", &[("Host", "evil.example:80")], "").0, 403);
    let evil = [ok[0], ok[1], ("Origin", "http://evil.example")];
    assert_eq!(fetch(addr, "POST", "/api/get_app_info", &evil, "").0, 403);

    let (st, info) = fetch(addr, "POST", "/api/get_app_info", &ok, "");
    assert_eq!(st, 200, "{info}");
    let info: Value = serde_json::from_str(&info).unwrap();
    assert_eq!(info["effective"]["provider"], "scripted");
    assert_eq!(info["plugins"][0]["name"], "none");

    // The window's own fonts are served without the token; anything else under /fonts/ is not.
    if leeway_app::web::UI_BUILT {
        let mut raw = Vec::new();
        request(addr, "GET", "/fonts/inter-latin-wght-normal.woff2", &[("Host", &host)], "")
            .read_to_end(&mut raw)
            .unwrap();
        assert!(raw.starts_with(b"HTTP/1.1 200"));
        assert!(raw.windows(10).any(|w| w == b"font/woff2"));
    }
    assert_eq!(fetch(addr, "GET", "/fonts/../index.html", &[("Host", &host)], "").0, 404);
    assert_eq!(fetch(addr, "GET", "/assets/../../Cargo.toml", &[("Host", &host)], "").0, 404);
    assert_eq!(fetch(addr, "GET", "/app.js", &[("Host", &host)], "").0, 404);

    // The window keeps its own look and view choices; the backend saves only its own settings.
    let save = json!({"settings": {"appearance": {"theme": "dark"}, "session": {"transcript": "verbose", "width": "wide", "titles": false}}});
    let (st, saved) = fetch(addr, "POST", "/api/save_settings", &ok, &save.to_string());
    assert_eq!(st, 200, "{saved}");
    let saved: Value = serde_json::from_str(&saved).unwrap();
    assert!(saved["settings"].get("appearance").is_none() && saved["legacy_ui"].is_null(), "{saved}");
    assert_eq!(
        saved["settings"]["session"],
        json!({"suggestions": false, "titles": false, "archive_after_days": 0, "start_at_login": true})
    );

    let (st, e) = fetch(addr, "POST", "/api/nope", &ok, "{}");
    assert_eq!(st, 400);
    assert!(e.contains("unknown command"));

    // Retired routes are absent at the actual HTTP dispatch boundary. Existing storage is not
    // read or rewritten, even if it happens to be invalid JSON, and hidden lanes cannot be opened.
    let home = tmp.path().join("home");
    let old_channels = home.join("bot-channels.json");
    let old_bytes = b"retired discussion data";
    std::fs::write(&old_channels, old_bytes).unwrap();
    let hidden =
        leeway_core::session::Session::create(&home.join("sessions"), &work, &leeway_core::Config::default()).unwrap();
    let mut meta = serde_json::to_value(hidden.load_meta().unwrap()).unwrap();
    let id = meta["session_id"].as_str().unwrap().to_owned();
    meta["channel_interaction"] = json!(true);
    let old_meta = serde_json::to_vec(&meta).unwrap();
    std::fs::write(hidden.meta_path(), &old_meta).unwrap();
    for cmd in [
        "list_bot_channels",
        "create_bot_channel",
        "update_bot_channel_participants",
        "post_bot_channel_note",
        "toggle_bot_channel_reaction",
    ] {
        let (status, error) = fetch(addr, "POST", &format!("/api/{cmd}"), &ok, "{}");
        assert_eq!(status, 400, "{cmd}: {error}");
        assert!(error.contains("unknown command"), "{cmd}: {error}");
    }
    let (status, listed) = fetch(addr, "POST", "/api/list_sessions", &ok, "{}");
    assert_eq!(status, 200, "{listed}");
    assert!(!listed.contains(&id), "{listed}");
    for cmd in ["read_session", "resume_session", "delete_session"] {
        let (status, _) = fetch(addr, "POST", &format!("/api/{cmd}"), &ok, &json!({"id": id}).to_string());
        assert_eq!(status, 400, "{cmd}");
    }
    assert_eq!(std::fs::read(&old_channels).unwrap(), old_bytes);
    assert_eq!(std::fs::read(hidden.meta_path()).unwrap(), old_meta);

    // Listen to the events before starting the session.
    let events = request(addr, "POST", "/api/events", &ok, "");
    let mut events = BufReader::new(events);

    let (st, opened) = fetch(addr, "POST", "/api/new_session", &ok, &json!({"workdir": work}).to_string());
    assert_eq!(st, 200, "{opened}");
    let opened: Value = serde_json::from_str(&opened).unwrap();
    assert_eq!(opened["provider"], "scripted");
    let worker = opened["worker"].as_u64().unwrap();

    let (st, _) = fetch(addr, "POST", "/api/send_message", &ok, r#"{"text":"make a file"}"#);
    assert_eq!(st, 200);

    let mut kinds = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut line = String::new();
    while Instant::now() < deadline {
        line.clear();
        if events.read_line(&mut line).unwrap() == 0 {
            break;
        }
        let Some(data) = line.strip_prefix("data: ") else { continue };
        let ev: Value = serde_json::from_str(data.trim()).unwrap();
        assert_eq!(ev["worker"].as_u64(), Some(worker));
        kinds.push(ev["kind"].as_str().unwrap().to_string());
        if ev["kind"] == "turn_end" {
            assert_eq!(ev["ok"], true, "{ev}");
        }
        // The activity report is worked out just after turn_end, so wait for it before asking for it below.
        if ev["kind"] == "activity" && kinds.iter().any(|k| k == "turn_end") {
            break;
        }
    }
    for k in ["session", "model_call", "tool_start", "tool_end", "assistant", "turn_end"] {
        assert!(kinds.iter().any(|x| x == k), "no {k} event in {kinds:?}");
    }
    assert_eq!(std::fs::read_to_string(work.join("made.txt")).unwrap().trim(), "hi");

    // The activity panel's report: the session's folder and its context, counted by kind.
    let (st, a) = fetch(addr, "POST", "/api/session_activity", &ok, "");
    assert_eq!(st, 200, "{a}");
    let a: Value = serde_json::from_str(&a).unwrap();
    assert_eq!(a["workdir"], json!(work));
    assert!(a["session_id"].is_string());
    assert_eq!(a["session"]["id"], a["session_id"]);
    assert!(a["session"]["dir"].as_str().unwrap().ends_with(a["session_id"].as_str().unwrap()));
    assert!(a["session"]["created"].is_f64());
    let cats: Vec<&str> =
        a["context"]["categories"].as_array().unwrap().iter().map(|c| c["key"].as_str().unwrap()).collect();
    assert_eq!(
        cats,
        [
            "system_prompt",
            "system_tools",
            "mcp_tools",
            "mcp_instructions",
            "memory_files",
            "skills",
            "environment",
            "messages"
        ]
    );
    assert_eq!(a["context"]["system_tools"][0]["name"], "bash");
    // The window's script draws that report and the workbenches' structure viewer.
    if leeway_app::web::UI_BUILT {
        let script =
            page.split('"').find(|p| p.starts_with("/assets/index-") && p.ends_with(".js")).expect("the page's script");
        let (st, js) = fetch(addr, "GET", script, &[("Host", &host)], "");
        assert_eq!(st, 200);
        assert!(js.contains("Sizes are estimates, at about four characters a token."));
        assert!(js.contains("alpha-carbon trace"));
    }

    // Undo takes the message back, and the file with it.
    let (st, _) = fetch(addr, "POST", "/api/undo", &ok, "");
    assert_eq!(st, 200);
    let mut saw_history = false;
    while Instant::now() < deadline {
        line.clear();
        if events.read_line(&mut line).unwrap() == 0 {
            break;
        }
        let Some(data) = line.strip_prefix("data: ") else { continue };
        let ev: Value = serde_json::from_str(data.trim()).unwrap();
        if ev["kind"] == "history" {
            saw_history = true;
            assert_eq!(ev["entries"].as_array().unwrap().len(), 0, "{ev}");
        }
        if ev["kind"] == "idle" {
            break;
        }
    }
    assert!(saw_history);
    assert!(!work.join("made.txt").exists());

    let (st, rows) = fetch(addr, "POST", "/api/list_sessions", &ok, "{}");
    assert_eq!(st, 200);
    assert_eq!(serde_json::from_str::<Value>(&rows).unwrap().as_array().unwrap().len(), 1);
}

#[test]
fn answers_to_the_names_it_was_given() {
    let registry: BaseRegistry = Arc::new(|config, cwd, _| Ok(Registry::core(config, cwd)));
    let local = std::net::IpAddr::from([127, 0, 0, 1]);
    let names = vec!["box.tail1.ts.net".to_string()];
    let server = Server::bind_on(&[local], 0, &names, "k".repeat(64), registry, vec![]).unwrap();
    let addr = server.addr();
    let token = server.token().to_string();
    std::thread::spawn(move || server.run());

    // Through a proxy such as `tailscale serve`, the browser's name arrives as the Host, and its page as the Origin.
    let proxied = [("Host", "box.tail1.ts.net"), ("Origin", "https://box.tail1.ts.net"), ("X-Leeway-Token", &token)];
    assert_eq!(fetch(addr, "GET", "/", &proxied[..1], "").0, 200);
    let (st, body) = fetch(addr, "POST", "/api/no_such_command", &proxied, "");
    assert_ne!(st, 403, "{body}");
    assert_ne!(st, 401, "{body}");
    assert_eq!(fetch(addr, "POST", "/api/get_app_info", &proxied[..2], "").0, 401);
    let other = [("Host", "other.tail1.ts.net"), ("X-Leeway-Token", &token)];
    assert_eq!(fetch(addr, "POST", "/api/get_app_info", &other, "").0, 403);
    let page = [("Host", "box.tail1.ts.net"), ("Origin", "https://evil.example"), ("X-Leeway-Token", &token)];
    assert_eq!(fetch(addr, "POST", "/api/get_app_info", &page, "").0, 403);
}

#[test]
fn listens_only_where_the_network_is_private() {
    let all = leeway_app::web::access::interfaces();
    #[cfg(unix)]
    assert!(all.iter().any(|(_, ip)| ip.is_loopback()), "{all:?}");
    assert!(leeway_app::web::access::listen_addresses("0.0.0.0", &all).is_err());
    assert!(leeway_app::web::access::listen_addresses("localhost", &all).is_ok());
}

/// The `leeway_device=…` cookie a response sets, as the browser sends it back.
fn set_cookie(raw: &str) -> Option<String> {
    let line = raw.lines().find(|l| l.to_ascii_lowercase().starts_with("set-cookie:"))?;
    Some(line.split_once(':')?.1.trim().split(';').next()?.to_string())
}

#[test]
fn a_browser_signs_in_once() {
    let home = tempfile::tempdir().unwrap();
    let registry: BaseRegistry = Arc::new(|config, cwd, _| Ok(Registry::core(config, cwd)));
    let local = std::net::IpAddr::from([127, 0, 0, 1]);
    let server = Server::bind_on(&[local], 0, &[], "a".repeat(64), registry, vec![])
        .unwrap()
        .with_home(home.path().to_path_buf());
    let addr = server.addr();
    std::thread::spawn(move || server.run());
    let host = format!("127.0.0.1:{}", addr.port());
    let h = host.as_str();
    let raw = |method: &str, path: &str, headers: &[(&str, &str)], body: &str| {
        let mut s = request(addr, method, path, headers, body);
        let mut raw = String::new();
        s.read_to_string(&mut raw).unwrap();
        raw
    };
    let status = |raw: &str| raw.split_whitespace().nth(1).unwrap().parse::<u16>().unwrap();

    let (_, body) = fetch(addr, "GET", "/auth/status", &[("Host", h)], "");
    assert_eq!(body, r#"{"signed_in":false}"#);
    // Signing in needs the request header, and the right key.
    let req = ("X-Leeway-Request", "1");
    assert_eq!(fetch(addr, "POST", "/auth/sign-in", &[("Host", h)], r#"{"key":"aaa"}"#).0, 403);
    assert_eq!(fetch(addr, "POST", "/auth/sign-in", &[("Host", h), req], r#"{"key":"bbb"}"#).0, 401);
    let key = format!(r#"{{"key":"{}"}}"#, "A".repeat(64));
    let ua = ("User-Agent", "Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) Version/18.1 Mobile Safari/604.1");
    let signed = raw("POST", "/auth/sign-in", &[("Host", h), req, ua, ("Origin", &format!("http://{h}"))], &key);
    assert_eq!(status(&signed), 200, "{signed}");
    assert!(signed.contains("HttpOnly; SameSite=Strict"));
    assert!(!signed.contains("Secure"));
    let cookie = set_cookie(&signed).unwrap();
    assert!(cookie.starts_with("leeway_device="));
    let c = ("Cookie", cookie.as_str());

    // The cookie works for calls only beside the request header; images and players need only the cookie.
    let (_, body) = fetch(addr, "GET", "/auth/status", &[("Host", h), c], "");
    assert_eq!(body, r#"{"signed_in":true}"#);
    assert_eq!(fetch(addr, "POST", "/api/web_devices", &[("Host", h), c], "").0, 401);
    let (st, list) = fetch(addr, "POST", "/api/web_devices", &[("Host", h), c, req], "");
    assert_eq!(st, 200, "{list}");
    let list: Value = serde_json::from_str(&list).unwrap();
    assert_eq!(list[0]["name"], "Safari on iPhone");
    assert_eq!(list[0]["current"], true);
    assert_ne!(fetch(addr, "GET", "/media/nope/nope", &[("Host", h), c], "").0, 401);
    assert_eq!(fetch(addr, "GET", "/media/nope/nope", &[("Host", h)], "").0, 401);
    // A page of another site can't use it.
    let evil = [("Host", h), c, req, ("Origin", "https://evil.example")];
    assert_eq!(fetch(addr, "POST", "/api/web_devices", &evil, "").0, 403);

    // Over HTTPS the cookie goes over HTTPS only.
    let https = raw("POST", "/auth/sign-in", &[("Host", h), req, ("X-Forwarded-Proto", "https")], &key);
    assert!(https.contains("; Secure"), "{https}");

    // Signing out ends it.
    let out = raw("POST", "/auth/sign-out", &[("Host", h), c, req], "");
    assert!(out.contains("Max-Age=0"));
    assert_eq!(fetch(addr, "POST", "/api/web_devices", &[("Host", h), c, req], "").0, 401);

    // Wrong keys make the next try wait, the right one included.
    for _ in 0..5 {
        fetch(addr, "POST", "/auth/sign-in", &[("Host", h), req], r#"{"key":"nope"}"#);
    }
    let (st, body) = fetch(addr, "POST", "/auth/sign-in", &[("Host", h), req], &key);
    assert_eq!(st, 429, "{body}");
    assert!(body.contains("Try again in"));
}
