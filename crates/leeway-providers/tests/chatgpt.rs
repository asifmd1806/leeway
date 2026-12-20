//! Sign in with ChatGPT against a stand-in for OpenAI's sign-in server and API: registration, the ID token check,
//! renewal, a streamed request, the plan's usage limit, and sign-out.
#![allow(clippy::unwrap_used)]

use base64::Engine;
use leeway_core::item::Item;
use leeway_core::provider::{Provider, ProviderError, Request};
use leeway_core::Config;
use leeway_providers::chatgpt::{self, ChatGpt, Endpoints, Store};
use leeway_providers::cloud;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Default)]
struct Shared {
    nonce: String,
    requests: Vec<(String, String, String)>, // (request line, authorization, body)
    refreshes: u32,
    limit_next: bool,
}

fn b64url(b: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b)
}

/// A throwaway RSA key (PEM) and its public modulus, made with openssl.
fn key() -> Option<(String, Vec<u8>)> {
    let out = std::process::Command::new("openssl")
        .args(["genpkey", "-algorithm", "RSA", "-pkeyopt", "rsa_keygen_bits:2048"])
        .output()
        .ok()?;
    let pem = String::from_utf8(out.stdout).ok()?;
    let mut child = std::process::Command::new("openssl")
        .args(["rsa", "-noout", "-modulus"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .ok()?;
    child.stdin.take()?.write_all(pem.as_bytes()).ok()?;
    let out = child.wait_with_output().ok()?;
    let hex = String::from_utf8(out.stdout).ok()?.trim().strip_prefix("Modulus=")?.to_string();
    let n = (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap()).collect();
    Some((pem, n))
}

fn stand_in(pem: String, n: Vec<u8>) -> (String, Arc<Mutex<Shared>>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    let shared = Arc::new(Mutex::new(Shared::default()));
    let (sh, b) = (shared.clone(), base.clone());
    std::thread::spawn(move || {
        for s in l.incoming() {
            let mut s = s.unwrap();
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut line = String::new();
            r.read_line(&mut line).unwrap();
            let (mut len, mut auth) = (0usize, String::new());
            loop {
                let mut h = String::new();
                r.read_line(&mut h).unwrap();
                if h == "\r\n" {
                    break;
                }
                let (k, v) = h.trim_end().split_once(':').unwrap();
                match k.to_ascii_lowercase().as_str() {
                    "content-length" => len = v.trim().parse().unwrap(),
                    "authorization" => auth = v.trim().to_string(),
                    _ => {}
                }
            }
            let mut body = vec![0; len];
            r.read_exact(&mut body).unwrap();
            let body = String::from_utf8_lossy(&body).to_string();
            let path = line.split_whitespace().nth(1).unwrap_or("").to_string();
            let mut g = sh.lock().unwrap();
            g.requests.push((line.clone(), auth.clone(), body.clone()));
            let now = cloud::now_secs();
            let (status, ctype, out) = match path.as_str() {
                "/.well-known/openid-configuration" => (
                    200,
                    "application/json",
                    json!({"jwks_uri": format!("{b}/jwks"), "revocation_endpoint": format!("{b}/revoke")}).to_string(),
                ),
                "/jwks" => (
                    200,
                    "application/json",
                    json!({"keys": [{"kty": "RSA", "kid": "k1", "n": b64url(&n), "e": "AQAB"}]}).to_string(),
                ),
                "/api/accounts/oauth/token" if body.contains("grant_type=authorization_code") => {
                    assert!(
                        body.contains("client_id=oaiapp_test")
                            && body.contains("code=the-code")
                            && body.contains("code_verifier=")
                    );
                    let claims = json!({"iss": b, "aud": "oaiapp_test", "sub": "user-1", "email": "a@example.com",
                        "exp": now + 3600, "iat": now, "nonce": g.nonce});
                    let id = cloud::rs256_jwt(&claims, &pem, Some("k1")).unwrap();
                    (
                        200,
                        "application/json",
                        json!({"access_token": "at-1", "refresh_token": "rt-1", "id_token": id,
                        "token_type": "Bearer", "expires_in": 3600, "scope": chatgpt::SCOPE})
                        .to_string(),
                    )
                }
                "/api/accounts/oauth/token" => {
                    assert!(body.contains("grant_type=refresh_token") && body.contains("client_id=oaiapp_test"));
                    g.refreshes += 1;
                    let n = g.refreshes + 1;
                    (
                        200,
                        "application/json",
                        json!({"access_token": format!("at-{n}"), "refresh_token": format!("rt-{n}"),
                        "token_type": "Bearer", "expires_in": 3600})
                        .to_string(),
                    )
                }
                "/v1/responses" if g.limit_next => (
                    429,
                    "application/json",
                    json!({"error": {"code": "subscription_sharing_usage_limit_exceeded", "message": "limit"}})
                        .to_string(),
                ),
                "/v1/responses" => (
                    200,
                    "text/event-stream",
                    format!(
                        "event: response.output_text.delta\ndata: {}\n\nevent: response.completed\ndata: {}\n\n",
                        json!({"type": "response.output_text.delta", "delta": "Hi"}),
                        json!({"type": "response.completed", "response": {"status": "completed",
                            "output": [{"type": "message", "content": [{"type": "output_text", "text": "Hi"}]}],
                            "usage": {"input_tokens": 3, "output_tokens": 1}}})
                    ),
                ),
                "/revoke" => (200, "application/json", String::new()),
                _ => (404, "text/plain", String::new()),
            };
            drop(g);
            let head = format!(
                "HTTP/1.1 {status} X\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                out.len()
            );
            let _ = s.write_all(head.as_bytes());
            let _ = s.write_all(out.as_bytes());
        }
    });
    (base, shared)
}

#[test]
fn sign_in_renew_use_and_sign_out() {
    // Saved sign-ins are encrypted; a key in the environment keeps the test off the real keychain.
    std::env::set_var("LEEWAY_VAULT_KEY", "11".repeat(32));
    let Some((pem, n)) = key() else { return };
    if TcpListener::bind(("127.0.0.1", chatgpt::REGISTER_PORT)).is_err() {
        return; // The first sign-in needs that port; something else holds it here.
    }
    let (base, shared) = stand_in(pem, n);
    let ep = Endpoints { issuer: base.clone(), api: format!("{base}/v1") };
    let dir = std::env::temp_dir().join(format!("leeway-chatgpt-{}", std::process::id()));
    let path = dir.join("chatgpt.json");

    // The "browser": note the nonce, then come back to the loopback address as OpenAI would.
    let sh = shared.clone();
    let browser = move |url: &str| {
        let q = chatgpt::query_params(url);
        assert_eq!(q["client_id"], "dynamic_agent_client");
        assert_eq!(q["agent_name_hint"], "Leeway");
        assert_eq!(q["redirect_uri"], "http://127.0.0.1:1455/auth/callback");
        sh.lock().unwrap().nonce = q["nonce"].clone();
        let back = format!("{}?code=the-code&state={}&client_id=oaiapp_test", q["redirect_uri"], q["state"]);
        std::thread::spawn(move || ureq::get(&back).call().unwrap().into_string().unwrap());
    };
    let a = chatgpt::login(&ep, &path, None, false, &browser, Duration::from_secs(20)).unwrap();
    assert_eq!(
        (a.client_id.as_str(), a.sub.as_str(), a.email.as_deref()),
        ("oaiapp_test", "user-1", Some("a@example.com"))
    );
    let store = Store::load(&path).unwrap();
    assert!(store.host_id.starts_with("urn:uuid:"));
    assert_eq!(store.active().unwrap().refresh_token, "rt-1");

    // A current token is used as is; a forced renewal rotates both tokens.
    assert_eq!(chatgpt::access_token(&ep, &path, false).unwrap(), "at-1");
    assert_eq!(chatgpt::access_token(&ep, &path, true).unwrap(), "at-2");
    assert_eq!(Store::load(&path).unwrap().active().unwrap().refresh_token, "rt-2");

    // A request goes to the public Responses API, streamed and not stored.
    let p = ChatGpt::with(ep.clone(), path.clone());
    let cfg = Config { model: "gpt-test".into(), max_output_tokens: Some(100), ..Config::default() };
    let items = vec![Item::user_text("hello")];
    let req = Request { system: "sys", items: &items, tools: &[], config: &cfg, session_id: "s" };
    let r = p.complete(&req).unwrap();
    assert_eq!(r.items, vec![Item::Assistant { text: "Hi".into() }]);
    {
        let g = shared.lock().unwrap();
        let (line, auth, body) = g.requests.iter().rev().find(|r| r.0.contains("/v1/responses")).unwrap();
        assert!(line.starts_with("POST "));
        assert_eq!(auth, "Bearer at-2");
        let sent: Value = serde_json::from_str(body).unwrap();
        assert_eq!((sent["store"].clone(), sent["stream"].clone()), (json!(false), json!(true)));
        assert!(sent.get("max_output_tokens").is_none());
    }

    // The plan's usage limit stops the work instead of being retried.
    shared.lock().unwrap().limit_next = true;
    match p.complete(&req) {
        Err(ProviderError::Other(m)) => assert!(m.contains("usage limit"), "{m}"),
        other => panic!("expected the usage limit, got {other:?}"),
    }

    // Sign-out revokes the refresh token and keeps the registration.
    let (who, confirmed) = chatgpt::logout(&ep, &path).unwrap();
    assert_eq!(who, "a@example.com");
    assert!(confirmed);
    let store = Store::load(&path).unwrap();
    let a = store.active().unwrap();
    assert!(!a.signed_in() && a.client_id == "oaiapp_test");
    assert!(shared.lock().unwrap().requests.iter().any(|r| r.0.contains("/revoke") && r.2.contains("token=rt-2")));
    let _ = std::fs::remove_dir_all(&dir);
}
