//! MCP sign-in against a stand-in that plays both the MCP server and its authorization server: discovery from the
//! 401 challenge, client registration, the browser step (done by the test), PKCE and `resource` checks, token use,
//! renewal after a 401 and when the token runs out, `insufficient_scope`, and sign-out with revocation.
#![allow(clippy::unwrap_used)]

use leeway_core::tool::{Tool, ToolContext};
use leeway_core::Config;
use leeway_mcp::auth::{self, OAuthSettings, Store};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Default)]
struct State {
    base: String,
    /// code -> (challenge, resource, client id, redirect uri)
    codes: HashMap<String, (String, String, String, String)>,
    registered: Vec<Value>,
    valid: Vec<String>,
    refresh: Vec<String>,
    revoked: Vec<String>,
    token_requests: Vec<HashMap<String, String>>,
    issued: u32,
    /// Answer tools/call with 403 insufficient_scope.
    need_scope: bool,
    expires_in: u64,
}

struct Req {
    method: String,
    target: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

fn read_req(s: &TcpStream) -> Option<Req> {
    let mut r = BufReader::new(s);
    let mut line = String::new();
    r.read_line(&mut line).ok()?;
    let mut p = line.split_whitespace();
    let (method, target) = (p.next()?.to_string(), p.next()?.to_string());
    let mut headers = HashMap::new();
    loop {
        let mut h = String::new();
        if r.read_line(&mut h).ok()? == 0 || h == "\r\n" {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }
    let len: usize = headers.get("content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
    let mut body = vec![0; len];
    r.read_exact(&mut body).ok()?;
    Some(Req { method, target, headers, body })
}

fn respond(mut s: &TcpStream, status: u16, extra: &str, body: &Value) {
    let b = body.to_string();
    let _ = s.write_all(
        format!("HTTP/1.1 {status} X\r\nContent-Type: application/json\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{b}", b.len())
            .as_bytes(),
    );
}

fn form(body: &[u8]) -> HashMap<String, String> {
    leeway_providers::chatgpt::query_params(&format!("?{}", String::from_utf8_lossy(body)))
}

fn handle(s: TcpStream, st: &Mutex<State>) {
    let Some(req) = read_req(&s) else { return };
    let path = req.target.split('?').next().unwrap_or("").to_string();
    let mut st = st.lock().unwrap();
    let base = st.base.clone();
    match (req.method.as_str(), path.as_str()) {
        ("POST", "/mcp") => {
            let token = req.headers.get("authorization").and_then(|a| a.strip_prefix("Bearer ")).unwrap_or("");
            if !st.valid.iter().any(|t| t == token) {
                let h = format!(
                    "WWW-Authenticate: Bearer resource_metadata=\"{base}/.well-known/oauth-protected-resource/mcp\", scope=\"tools.read\"\r\n"
                );
                return respond(&s, 401, &h, &json!({"error": "unauthorized"}));
            }
            let m: Value = serde_json::from_slice(&req.body).unwrap();
            let Some(id) = m.get("id").cloned() else {
                return respond(&s, 202, "", &json!({}));
            };
            let result = match m["method"].as_str().unwrap_or("") {
                "initialize" => {
                    json!({"protocolVersion": "2025-06-18", "capabilities": {"tools": {}}, "serverInfo": {"name": "web"}})
                }
                "tools/list" => {
                    json!({"tools": [{"name": "echo", "inputSchema": {"type": "object"}}]})
                }
                "tools/call" if st.need_scope => {
                    let h = "WWW-Authenticate: Bearer error=\"insufficient_scope\", scope=\"tools.write\"\r\n";
                    return respond(&s, 403, h, &json!({}));
                }
                "tools/call" => {
                    json!({"content": [{"type": "text", "text": format!("hello with {token}")}]})
                }
                _ => json!({}),
            };
            respond(&s, 200, "", &json!({"jsonrpc": "2.0", "id": id, "result": result}))
        }
        ("GET", "/.well-known/oauth-protected-resource/mcp") => respond(
            &s,
            200,
            "",
            &json!({"resource": format!("{base}/mcp"), "authorization_servers": [format!("{base}/as")], "scopes_supported": ["tools.read", "tools.write"]}),
        ),
        ("GET", "/.well-known/oauth-authorization-server/as") => respond(
            &s,
            200,
            "",
            &json!({"issuer": format!("{base}/as"), "authorization_endpoint": format!("{base}/as/authorize"),
                    "token_endpoint": format!("{base}/as/token"), "registration_endpoint": format!("{base}/as/register"),
                    "revocation_endpoint": format!("{base}/as/revoke"), "code_challenge_methods_supported": ["S256"],
                    "authorization_response_iss_parameter_supported": true}),
        ),
        ("POST", "/as/register") => {
            let v: Value = serde_json::from_slice(&req.body).unwrap();
            st.registered.push(v);
            respond(
                &s,
                201,
                "",
                &json!({"client_id": format!("client{}", st.registered.len()), "token_endpoint_auth_method": "none"}),
            )
        }
        ("POST", "/as/token") => {
            let f = form(&req.body);
            st.token_requests.push(f.clone());
            let ok = match f.get("grant_type").map(String::as_str) {
                Some("authorization_code") => match st.codes.remove(f.get("code").map(String::as_str).unwrap_or("")) {
                    Some((challenge, resource, client, redirect)) => {
                        let verifier = f.get("code_verifier").cloned().unwrap_or_default();
                        leeway_providers::chatgpt::pkce_challenge(&verifier) == challenge
                            && f.get("resource") == Some(&resource)
                            && f.get("client_id") == Some(&client)
                            && f.get("redirect_uri") == Some(&redirect)
                    }
                    None => false,
                },
                Some("refresh_token") => {
                    let rt = f.get("refresh_token").cloned().unwrap_or_default();
                    let ok = st.refresh.contains(&rt) && f.get("resource") == Some(&format!("{base}/mcp"));
                    st.refresh.retain(|x| *x != rt); // rotating refresh tokens
                    ok
                }
                _ => false,
            };
            if !ok {
                return respond(&s, 400, "", &json!({"error": "invalid_grant"}));
            }
            st.issued += 1;
            let (at, rt) = (format!("at{}", st.issued), format!("rt{}", st.issued));
            st.valid.push(at.clone());
            st.refresh.push(rt.clone());
            let exp = st.expires_in;
            respond(
                &s,
                200,
                "",
                &json!({"access_token": at, "token_type": "Bearer", "expires_in": exp, "refresh_token": rt, "scope": "tools.read"}),
            )
        }
        ("POST", "/as/revoke") => {
            let f = form(&req.body);
            st.revoked.push(f.get("token").cloned().unwrap_or_default());
            respond(&s, 200, "", &json!({}))
        }
        _ => respond(&s, 404, "", &json!({})),
    }
}

fn server() -> (String, Arc<Mutex<State>>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    let st = Arc::new(Mutex::new(State { base: base.clone(), expires_in: 3600, ..Default::default() }));
    let st2 = st.clone();
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let st = st2.clone();
            std::thread::spawn(move || handle(s, &st));
        }
    });
    (base, st)
}

/// The person's browser: approve at the authorization endpoint by sending the redirect with a code.
fn browser(st: Arc<Mutex<State>>) -> impl Fn(&str) {
    move |url: &str| {
        let p = leeway_providers::chatgpt::query_params(url);
        assert_eq!(p["response_type"], "code");
        assert_eq!(p["code_challenge_method"], "S256");
        assert!(p["resource"].ends_with("/mcp"));
        assert_eq!(p["scope"], "tools.read");
        let code = format!("code-{}", p["state"].len());
        let (base, redirect) = {
            let mut s = st.lock().unwrap();
            s.codes.insert(
                code.clone(),
                (p["code_challenge"].clone(), p["resource"].clone(), p["client_id"].clone(), p["redirect_uri"].clone()),
            );
            (s.base.clone(), p["redirect_uri"].clone())
        };
        let target = format!(
            "{redirect}?code={code}&state={}&iss={}",
            leeway_providers::sigv4::uri_encode(&p["state"]),
            leeway_providers::sigv4::uri_encode(&format!("{base}/as"))
        );
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            let _ = ureq::get(&target).call();
        });
    }
}

fn call_echo(c: &leeway_mcp::Connected) -> Result<String, String> {
    let dir = tempfile::tempdir().unwrap();
    let config = Config::default();
    let ctx = ToolContext {
        workdir: dir.path(),
        session_dir: dir.path(),
        output_path: dir.path().join("o.txt"),
        config: &config,
        cancel: Arc::new(AtomicBool::new(false)),
        env: Default::default(),
        budget: Default::default(),
        sandbox: None,
    };
    c.tools[0].call(&json!({}), &ctx)
}

#[test]
fn sign_in_use_renew_and_sign_out() {
    // Saved sign-ins are encrypted; a key in the environment keeps the test off the real keychain.
    std::env::set_var("LEEWAY_VAULT_KEY", "11".repeat(32));
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join("mcp.json");
    leeway_mcp::set_auth_path(Some(path.clone()));
    let (base, st) = server();
    let url = format!("{base}/mcp");
    let servers = json!({"web": {"url": url}});
    let servers = servers.as_object().unwrap();

    // Not signed in: the server is reported with how to sign in.
    let c = leeway_mcp::connect(servers, &std::env::temp_dir());
    assert!(c.tools.is_empty());
    assert!(
        c.failures[0].error.contains("web asks for sign-in: run `leeway mcp login web`"),
        "{}",
        c.failures[0].error
    );

    // Discovery from the challenge, registration with a loopback redirect, PKCE, resource, iss.
    let d = auth::discover(&url).unwrap().unwrap();
    assert_eq!(d.issuer, format!("{base}/as"));
    assert_eq!(d.scope.as_deref(), Some("tools.read"));
    let e = auth::login("web", &url, &OAuthSettings::default(), &path, &browser(st.clone()), Duration::from_secs(20))
        .unwrap();
    assert_eq!((e.client_id.as_str(), e.access_token.as_str(), e.refresh_token.as_str()), ("client1", "at1", "rt1"));
    assert!(
        e.registered && e.redirect_uri.starts_with("http://127.0.0.1:") && e.redirect_uri.ends_with("/auth/callback")
    );
    {
        let s = st.lock().unwrap();
        assert_eq!(s.registered[0]["redirect_uris"], json!([e.redirect_uri]));
        assert_eq!(s.registered[0]["token_endpoint_auth_method"], "none");
    }

    // Signed in: tools work with the token.
    let c = leeway_mcp::connect(servers, &std::env::temp_dir());
    assert!(c.failures.is_empty(), "{:?}", c.failures);
    assert_eq!(call_echo(&c), Ok("hello with at1".into()));

    // The server stops accepting the token: one renewal with the refresh token, then the call goes through.
    st.lock().unwrap().valid.retain(|t| t != "at1");
    assert_eq!(call_echo(&c), Ok("hello with at2".into()));
    let kept = Store::load(&path).unwrap();
    let k = kept.get(&url).unwrap();
    assert_eq!((k.access_token.as_str(), k.refresh_token.as_str()), ("at2", "rt2"));

    // A token that has run out is renewed before it is sent.
    let mut s = Store::load(&path).unwrap();
    s.servers.values_mut().next().unwrap().expires_at = 1;
    s.save(&path).unwrap();
    let c2 = leeway_mcp::connect(servers, &std::env::temp_dir());
    assert!(c2.failures.is_empty(), "{:?}", c2.failures);
    assert_eq!(call_echo(&c2), Ok("hello with at3".into()));

    // insufficient_scope: reported with the scope, and remembered for the next sign-in.
    st.lock().unwrap().need_scope = true;
    let err = call_echo(&c2).unwrap_err();
    assert!(err.contains("web needs more access (scope tools.write)"), "{err}");
    assert_eq!(Store::load(&path).unwrap().get(&url).unwrap().wanted_scope.as_deref(), Some("tools.write"));
    st.lock().unwrap().need_scope = false;

    // A refresh token the server no longer accepts ends the sign-in, with how to sign in again.
    {
        let mut st = st.lock().unwrap();
        st.valid.clear();
        st.refresh.clear();
    }
    let err = call_echo(&c2).unwrap_err();
    assert!(err.contains("the sign-in to web has ended (invalid_grant): run `leeway mcp login web`"), "{err}");
    assert!(!Store::load(&path).unwrap().get(&url).unwrap().signed_in());

    // Sign in again: the kept registration is reused when its redirect port is free; sign out revokes.
    let e = auth::login(
        "web",
        &url,
        &OAuthSettings { scope: Some("tools.read".into()), ..Default::default() },
        &path,
        &browser(st.clone()),
        Duration::from_secs(20),
    )
    .unwrap();
    assert_eq!(e.client_id, "client1");
    assert_eq!(st.lock().unwrap().registered.len(), 1);
    let (had, revoked) = auth::logout(&url, &OAuthSettings::default(), &path).unwrap();
    assert!(had && revoked);
    assert_eq!(st.lock().unwrap().revoked, vec![e.refresh_token.clone(), e.access_token.clone()]);
    assert!(Store::load(&path).unwrap().get(&url).is_none());
    leeway_mcp::set_auth_path(None);
}

#[test]
fn mismatched_resource_metadata_is_refused() {
    // A server whose metadata names another resource, and one without PKCE.
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    let b2 = base.clone();
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let Some(req) = read_req(&s) else { continue };
            let path = req.target.split('?').next().unwrap_or("").to_string();
            match path.as_str() {
                "/mcp" | "/nopkce" => respond(&s, 401, "WWW-Authenticate: Bearer\r\n", &json!({})),
                "/.well-known/oauth-protected-resource/mcp" => respond(
                    &s,
                    200,
                    "",
                    &json!({"resource": "https://elsewhere.example/mcp", "authorization_servers": [b2]}),
                ),
                "/.well-known/oauth-protected-resource/nopkce" => {
                    respond(&s, 200, "", &json!({"resource": format!("{b2}/nopkce"), "authorization_servers": [b2]}))
                }
                "/.well-known/oauth-authorization-server" => respond(
                    &s,
                    200,
                    "",
                    &json!({"issuer": b2, "authorization_endpoint": format!("{b2}/a"), "token_endpoint": format!("{b2}/t")}),
                ),
                _ => respond(&s, 404, "", &json!({})),
            }
        }
    });
    let e = auth::discover(&format!("{base}/mcp")).unwrap_err();
    assert!(e.contains("is for https://elsewhere.example/mcp"), "{e}");
    let e = auth::discover(&format!("{base}/nopkce")).unwrap_err();
    assert!(e.contains("does not list PKCE with S256"), "{e}");
}
