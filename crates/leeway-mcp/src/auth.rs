//! Sign-in for remote (Streamable HTTP) MCP servers, as the MCP authorization spec sets out:
//!
//! - A server that wants a token answers `401` with `WWW-Authenticate: Bearer resource_metadata="…"`. Leeway reads
//!   the server's Protected Resource Metadata (RFC 9728) from that address, or from `/.well-known/oauth-protected-resource`,
//!   to find its authorization server, then that server's metadata (RFC 8414, or OpenID Connect discovery).
//! - With no client id configured, Leeway registers itself (Dynamic Client Registration, RFC 7591) as a public client
//!   with a loopback redirect, and keeps the registration.
//! - `leeway mcp login NAME` runs the authorization code flow with PKCE (S256) in the browser, sends the `resource`
//!   parameter (RFC 8707) naming the MCP server, checks `state` (and `iss` when given, RFC 9207), and keeps the tokens
//!   in `~/.leeway/auth/mcp.json`, encrypted (see `leeway_secrets`) and readable by its owner only, one entry per server
//!   address.
//! - Instead of signing in, the person can give an API key the server hands out (`leeway mcp key NAME`, or the
//!   desktop app's settings). It is kept in the same file, sent as the Bearer token, and wins over a sign-in; signing
//!   in again or signing out forgets it.
//! - Each request carries `Authorization: Bearer …`; the access token is renewed with the refresh token as it runs
//!   out, and once more when the server rejects it. `403 insufficient_scope` is remembered, so the next sign-in asks
//!   for that scope.
//!
//! Servers from before this scheme (no resource metadata) are treated as their own authorization server, with
//! `/authorize`, `/token` and `/register` as defaults, as the 2025-03-26 revision of the spec did.

use leeway_providers::chatgpt::{pkce_challenge, random_token, wait_for_callback, FileLock};
use leeway_providers::{http, sigv4};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

/// What `mcp_servers.NAME.oauth` may set. Everything is optional.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OAuthSettings {
    /// A client id registered with the authorization server; without one Leeway registers itself.
    pub client_id: Option<String>,
    /// That client's secret, if it is a confidential client.
    pub client_secret: Option<String>,
    /// Scopes to ask for (space-separated), instead of those the server names.
    pub scope: Option<String>,
    /// The loopback port for the browser's redirect (some servers register a fixed redirect address).
    pub redirect_port: Option<u16>,
}

/// One server's registration and, while signed in, its tokens.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    /// The server's name in `mcp_servers` when it was signed in (for display).
    #[serde(default)]
    pub server: String,
    pub issuer: String,
    pub authorization_endpoint: String,
    pub token_endpoint: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revocation_endpoint: Option<String>,
    pub client_id: String,
    /// Only for a client Leeway registered itself and was given a secret.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_secret: Option<String>,
    /// `none`, `client_secret_post` or `client_secret_basic`.
    #[serde(default = "none_method")]
    pub token_auth: String,
    /// True when the client id came from dynamic registration (and can be registered again).
    #[serde(default)]
    pub registered: bool,
    pub redirect_uri: String,
    #[serde(default)]
    pub access_token: String,
    #[serde(default)]
    pub refresh_token: String,
    /// Unix seconds; 0 = not given.
    #[serde(default)]
    pub expires_at: u64,
    #[serde(default)]
    pub scope: String,
    /// Scope a server asked for in a `403 insufficient_scope`, for the next sign-in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wanted_scope: Option<String>,
}

fn none_method() -> String {
    "none".into()
}

impl Entry {
    pub fn signed_in(&self) -> bool {
        !self.access_token.is_empty()
    }
}

/// The contents of `mcp.json`: entries by the server's address.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Store {
    #[serde(default)]
    pub servers: BTreeMap<String, Entry>,
    /// API keys the person gave instead of signing in, by the server's address.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub keys: BTreeMap<String, String>,
}

pub fn default_path() -> PathBuf {
    leeway_core::config::home().join("auth").join("mcp.json")
}

impl Store {
    pub fn load(path: &Path) -> Result<Store, String> {
        match leeway_secrets::read(path)? {
            Some(t) => serde_json::from_str(&t).map_err(|e| format!("{} is unreadable: {e}", path.display())),
            None => Ok(Store::default()),
        }
    }

    /// Write the file atomically and encrypted (see `leeway_secrets`), readable by its owner only.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        leeway_secrets::write(path, &serde_json::to_string_pretty(self).map_err(|e| e.to_string())?)
    }

    pub fn get(&self, url: &str) -> Option<&Entry> {
        self.servers.get(&canonical_url(url))
    }

    /// The API key kept for the server at `url`.
    pub fn key(&self, url: &str) -> Option<&str> {
        self.keys.get(&canonical_url(url)).map(String::as_str).filter(|k| !k.is_empty())
    }

    /// Whether requests to `url` carry credentials: an API key, or a sign-in's token.
    pub fn signed_in(&self, url: &str) -> bool {
        self.key(url).is_some() || self.get(url).is_some_and(Entry::signed_in)
    }
}

/// Keep `key` as the API key for the server at `url`, or forget it (`None`). A key wins over a sign-in.
pub fn set_api_key(url: &str, key: Option<&str>, path: &Path) -> Result<(), String> {
    let resource = canonical_url(url);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("could not make {}: {e}", dir.display()))?;
    }
    let _lock = FileLock::take(lock_path(path))?;
    let mut store = Store::load(path)?;
    match key.map(str::trim).filter(|k| !k.is_empty()) {
        Some(k) => {
            if k.chars().any(|c| c.is_control() || c.is_whitespace()) {
                return Err("an API key is one word, with no spaces".into());
            }
            store.keys.insert(resource, k.to_string());
        }
        None => {
            store.keys.remove(&resource);
        }
    }
    store.save(path)
}

fn lock_path(path: &Path) -> PathBuf {
    path.with_extension("lock")
}

fn now() -> u64 {
    leeway_providers::cloud::now_secs()
}

// ------------------------------------------------------------------ addresses

/// Scheme, authority and the rest of an http(s) address.
fn split_url(url: &str) -> Option<(String, String, String)> {
    let (scheme, rest) = url.split_once("://")?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    if authority.is_empty() {
        return None;
    }
    Some((scheme.to_ascii_lowercase(), authority.to_ascii_lowercase(), tail.to_string()))
}

/// The server's address as the `resource` it is known by: lower-case scheme and host, no fragment, no lone
/// trailing slash.
pub fn canonical_url(url: &str) -> String {
    let url = url.trim();
    let Some((scheme, authority, tail)) = split_url(url) else {
        return url.to_string();
    };
    let tail = tail.split('#').next().unwrap_or("");
    let tail = if tail == "/" { "" } else { tail };
    format!("{scheme}://{authority}{tail}")
}

fn origin(url: &str) -> String {
    match split_url(url) {
        Some((s, a, _)) => format!("{s}://{a}"),
        None => url.to_string(),
    }
}

/// The path of an address, without query, fragment or trailing slash ("" for the root).
fn path_of(url: &str) -> String {
    let tail = split_url(url).map(|(_, _, t)| t).unwrap_or_default();
    let p = tail.split(['?', '#']).next().unwrap_or("");
    p.trim_end_matches('/').to_string()
}

/// Where a server's Protected Resource Metadata may be: the path-specific address first, then the root.
pub fn resource_metadata_urls(url: &str) -> Vec<String> {
    let (o, p) = (origin(url), path_of(url));
    let mut v = vec![];
    if !p.is_empty() {
        v.push(format!("{o}/.well-known/oauth-protected-resource{p}"));
    }
    v.push(format!("{o}/.well-known/oauth-protected-resource"));
    v
}

/// Where an authorization server's metadata may be, in the order the MCP spec gives.
pub fn authorization_metadata_urls(issuer: &str) -> Vec<String> {
    let (o, p) = (origin(issuer), path_of(issuer));
    if p.is_empty() {
        vec![format!("{o}/.well-known/oauth-authorization-server"), format!("{o}/.well-known/openid-configuration")]
    } else {
        vec![
            format!("{o}/.well-known/oauth-authorization-server{p}"),
            format!("{o}/.well-known/openid-configuration{p}"),
            format!("{o}{p}/.well-known/openid-configuration"),
        ]
    }
}

// ------------------------------------------------------------------ WWW-Authenticate

/// The parameters of a `Bearer` challenge.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Challenge {
    pub resource_metadata: Option<String>,
    pub scope: Option<String>,
    pub error: Option<String>,
    pub error_description: Option<String>,
}

/// Read the `Bearer` challenge of a `WWW-Authenticate` header, if it has one.
pub fn parse_challenge(header: &str) -> Option<Challenge> {
    let lower = header.to_ascii_lowercase();
    let mut start = None;
    let mut from = 0;
    while let Some(i) = lower[from..].find("bearer") {
        let at = from + i;
        let before_ok = at == 0 || matches!(lower.as_bytes()[at - 1], b' ' | b',');
        let after = lower.as_bytes().get(at + 6).copied();
        if before_ok && matches!(after, None | Some(b' ')) {
            start = Some(at + 6);
            break;
        }
        from = at + 6;
    }
    let s = &header[start?..];
    let b = s.as_bytes();
    let mut c = Challenge::default();
    let mut i = 0;
    loop {
        while i < b.len() && matches!(b[i], b' ' | b',' | b'\t') {
            i += 1;
        }
        let k0 = i;
        while i < b.len() && !matches!(b[i], b'=' | b' ' | b',') {
            i += 1;
        }
        if i >= b.len() || b[i] != b'=' {
            break; // the end, or another scheme
        }
        let key = s[k0..i].to_ascii_lowercase();
        i += 1;
        let mut val = String::new();
        if i < b.len() && b[i] == b'"' {
            i += 1;
            while i < b.len() && b[i] != b'"' {
                if b[i] == b'\\' && i + 1 < b.len() {
                    i += 1;
                }
                let ch = s[i..].chars().next().unwrap_or(' ');
                val.push(ch);
                i += ch.len_utf8();
            }
            i += 1;
        } else {
            let v0 = i;
            while i < b.len() && !matches!(b[i], b',' | b' ') {
                i += 1;
            }
            val = s[v0..i].to_string();
        }
        match key.as_str() {
            "resource_metadata" => c.resource_metadata = Some(val),
            "scope" => c.scope = Some(val),
            "error" => c.error = Some(val),
            "error_description" => c.error_description = Some(val),
            _ => {}
        }
    }
    Some(c)
}

// ------------------------------------------------------------------ discovery

/// What discovery found about where and how to sign in.
#[derive(Clone, Debug, Default)]
pub struct Discovery {
    pub issuer: String,
    pub authorization_endpoint: String,
    pub token_endpoint: String,
    pub registration_endpoint: Option<String>,
    pub revocation_endpoint: Option<String>,
    pub token_auth_methods: Vec<String>,
    pub iss_in_response: bool,
    /// Scopes the server named: the challenge's, else the resource metadata's `scopes_supported`.
    pub scope: Option<String>,
    /// No resource metadata: the server was treated as its own authorization server.
    pub legacy: bool,
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().filter_map(|x| x.as_str().map(str::to_string)).collect()
}

/// POST `initialize` without credentials: the status and the `WWW-Authenticate` header.
fn probe(url: &str) -> Result<(u16, Option<String>), String> {
    let agent = http::agent_for(url, Some(30), None);
    let body = json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {
        "protocolVersion": crate::PROTOCOL_VERSION, "capabilities": {},
        "clientInfo": {"name": "leeway", "version": leeway_core::VERSION}}});
    let r = agent
        .post(url)
        .set("Content-Type", "application/json")
        .set("Accept", "application/json, text/event-stream")
        .set("MCP-Protocol-Version", crate::PROTOCOL_VERSION)
        .send_json(body);
    match r {
        Ok(resp) => Ok((resp.status(), resp.header("www-authenticate").map(str::to_string))),
        Err(ureq::Error::Status(code, resp)) => Ok((code, resp.header("www-authenticate").map(str::to_string))),
        Err(e) => Err(format!("could not reach {url}: {e}")),
    }
}

fn get_doc(url: &str) -> Option<Value> {
    http::get_json(url, &[], 30).ok().filter(Value::is_object)
}

/// Find the authorization server for the MCP server at `url`. `Ok(None)`: the server does not ask for sign-in.
pub fn discover(url: &str) -> Result<Option<Discovery>, String> {
    let (status, header) = probe(url)?;
    let challenge = header.as_deref().and_then(parse_challenge).unwrap_or_default();
    let mut urls = vec![];
    if let Some(u) = &challenge.resource_metadata {
        if !u.starts_with("https://") && !u.starts_with("http://") {
            return Err(format!("the server named resource metadata at {u:?}, which is not an http(s) address"));
        }
        urls.push(u.clone());
    } else {
        urls = resource_metadata_urls(url);
    }
    let prm = urls.iter().find_map(|u| get_doc(u));
    let mut d = Discovery::default();
    let issuer = match &prm {
        Some(prm) => {
            let resource = prm["resource"].as_str().unwrap_or("");
            if !resource.is_empty() && canonical_url(resource) != canonical_url(url) {
                return Err(format!(
                    "the server's resource metadata is for {resource}, not {url}; not signing in to a mismatched server"
                ));
            }
            let servers = strings(&prm["authorization_servers"]);
            let Some(first) = servers.first() else {
                return Err("the server's resource metadata names no authorization server".into());
            };
            d.scope = challenge.scope.clone().or_else(|| {
                let s = strings(&prm["scopes_supported"]);
                (!s.is_empty()).then(|| s.join(" "))
            });
            first.trim_end_matches('/').to_string()
        }
        None if status == 401 => {
            d.legacy = true;
            d.scope = challenge.scope.clone();
            origin(url)
        }
        None => return Ok(None),
    };
    let meta = authorization_metadata_urls(&issuer).iter().find_map(|u| get_doc(u));
    match meta {
        Some(m) => {
            let given = m["issuer"].as_str().unwrap_or("").trim_end_matches('/');
            if !given.is_empty() && given != issuer && !d.legacy {
                return Err(format!("the authorization server's metadata names issuer {given}, not {issuer}"));
            }
            d.issuer = if given.is_empty() { issuer.clone() } else { given.to_string() };
            d.authorization_endpoint = m["authorization_endpoint"].as_str().unwrap_or("").to_string();
            d.token_endpoint = m["token_endpoint"].as_str().unwrap_or("").to_string();
            d.registration_endpoint = m["registration_endpoint"].as_str().map(str::to_string);
            d.revocation_endpoint = m["revocation_endpoint"].as_str().map(str::to_string);
            d.token_auth_methods = strings(&m["token_endpoint_auth_methods_supported"]);
            d.iss_in_response = m["authorization_response_iss_parameter_supported"].as_bool() == Some(true);
            if d.authorization_endpoint.is_empty() || d.token_endpoint.is_empty() {
                return Err(format!("the authorization server {issuer} lists no authorization or token endpoint"));
            }
            let pkce = strings(&m["code_challenge_methods_supported"]);
            if !pkce.iter().any(|x| x == "S256") {
                return Err(format!(
                    "the authorization server {issuer} does not list PKCE with S256 (code_challenge_methods_supported), \
                     which MCP sign-in requires"
                ));
            }
            if d.scope.is_none() {
                let s = strings(&m["scopes_supported"]);
                if d.legacy && !s.is_empty() {
                    d.scope = Some(s.join(" "));
                }
            }
        }
        None if d.legacy => {
            d.issuer = issuer.clone();
            d.authorization_endpoint = format!("{issuer}/authorize");
            d.token_endpoint = format!("{issuer}/token");
            d.registration_endpoint = Some(format!("{issuer}/register"));
        }
        None => return Err(format!("could not read the metadata of the authorization server {issuer}")),
    }
    Ok(Some(d))
}

// ------------------------------------------------------------------ sign-in

fn register(
    d: &Discovery,
    redirect_uri: &str,
    scope: Option<&str>,
) -> Result<(String, Option<String>, String), String> {
    let Some(endpoint) = &d.registration_endpoint else {
        return Err(format!(
            "the authorization server {} does not offer client registration; set \"oauth\": {{\"client_id\": \"…\"}} \
             for this server with a client id registered there",
            d.issuer
        ));
    };
    let mut body = json!({
        "client_name": "Leeway",
        "redirect_uris": [redirect_uri],
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "token_endpoint_auth_method": "none",
        "software_id": "leeway",
        "software_version": leeway_core::VERSION,
    });
    if let Some(s) = scope {
        body["scope"] = json!(s);
    }
    let r = http::post_json(endpoint, &[], &body, 30).map_err(|e| format!("client registration failed: {e}"))?;
    let id = r["client_id"].as_str().filter(|s| !s.is_empty()).ok_or("client registration returned no client_id")?;
    let secret = r["client_secret"].as_str().filter(|s| !s.is_empty()).map(str::to_string);
    let method = r["token_endpoint_auth_method"].as_str().map(str::to_string).unwrap_or_else(|| {
        if secret.is_some() {
            "client_secret_basic".into()
        } else {
            "none".into()
        }
    });
    Ok((id.to_string(), secret, method))
}

/// The client's credentials for a token request: form fields and headers.
fn client_auth<'a>(
    client_id: &'a str,
    secret: Option<&'a str>,
    method: &str,
    form: &mut Vec<(&'a str, &'a str)>,
) -> Vec<(&'static str, String)> {
    use base64::Engine;
    match (secret, method) {
        (Some(s), "client_secret_basic") => {
            let enc = |x: &str| sigv4::uri_encode(x);
            let pair = format!("{}:{}", enc(client_id), enc(s));
            vec![("Authorization", format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(pair)))]
        }
        (Some(s), _) => {
            form.push(("client_id", client_id));
            form.push(("client_secret", s));
            vec![]
        }
        (None, _) => {
            form.push(("client_id", client_id));
            vec![]
        }
    }
}

fn apply_tokens(e: &mut Entry, r: &Value) -> Result<(), String> {
    let access = r["access_token"].as_str().filter(|s| !s.is_empty()).ok_or("the token answer has no access_token")?;
    if let Some(t) = r["token_type"].as_str() {
        if !t.eq_ignore_ascii_case("bearer") {
            return Err(format!("the server issued a {t} token; MCP needs a Bearer token"));
        }
    }
    e.access_token = access.to_string();
    if let Some(rt) = r["refresh_token"].as_str().filter(|s| !s.is_empty()) {
        e.refresh_token = rt.to_string();
    }
    e.expires_at = r["expires_in"].as_u64().map(|s| now() + s).unwrap_or(0);
    if let Some(s) = r["scope"].as_str() {
        e.scope = s.to_string();
    }
    Ok(())
}

fn union(a: Option<&str>, b: Option<&str>) -> Option<String> {
    let mut out: Vec<&str> = vec![];
    for s in [a, b].into_iter().flatten() {
        for w in s.split_whitespace() {
            if !out.contains(&w) {
                out.push(w);
            }
        }
    }
    (!out.is_empty()).then(|| out.join(" "))
}

/// Sign in to the MCP server `name` at `url` in the browser and keep the tokens. `open` is given the address to
/// open. Returns the saved entry; an error says what went wrong in words for the person.
pub fn login(
    name: &str,
    url: &str,
    settings: &OAuthSettings,
    path: &Path,
    open: &dyn Fn(&str),
    timeout: Duration,
) -> Result<Entry, String> {
    let resource = canonical_url(url);
    let d = discover(url)?.ok_or_else(|| format!("{name} answered without asking for sign-in; nothing to do"))?;
    let store = Store::load(path)?;
    let old = store.servers.get(&resource).cloned();
    let scope = settings
        .scope
        .clone()
        .or_else(|| union(d.scope.as_deref(), old.as_ref().and_then(|o| o.wanted_scope.as_deref())));

    // The loopback redirect: a fixed port if configured, else the one a kept registration was made with.
    let same_issuer = old.as_ref().filter(|o| o.issuer == d.issuer);
    let kept_port = same_issuer
        .and_then(|o| o.redirect_uri.strip_prefix("http://127.0.0.1:"))
        .and_then(|r| r.split('/').next())
        .and_then(|p| p.parse::<u16>().ok());
    let want_port = settings.redirect_port.or(kept_port).unwrap_or(0);
    let listener = match TcpListener::bind(("127.0.0.1", want_port)) {
        Ok(l) => l,
        Err(_) if settings.redirect_port.is_none() && want_port != 0 => {
            TcpListener::bind(("127.0.0.1", 0)).map_err(|e| format!("could not listen on 127.0.0.1: {e}"))?
        }
        Err(e) => return Err(format!("could not listen on 127.0.0.1:{want_port} for the browser's redirect: {e}")),
    };
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let redirect_uri = format!("http://127.0.0.1:{port}/auth/callback");

    // The client: configured, kept from an earlier registration (same server and redirect), or registered now.
    let (client_id, secret, method, registered) = if let Some(id) = &settings.client_id {
        let method = if settings.client_secret.is_none() {
            "none".to_string()
        } else if d.token_auth_methods.iter().any(|m| m == "client_secret_basic") || d.token_auth_methods.is_empty() {
            "client_secret_basic".to_string()
        } else {
            "client_secret_post".to_string()
        };
        (id.clone(), None, method, false)
    } else if let Some(o) = same_issuer.filter(|o| o.registered && o.redirect_uri == redirect_uri) {
        (o.client_id.clone(), o.client_secret.clone(), o.token_auth.clone(), true)
    } else {
        let (id, secret, method) = register(&d, &redirect_uri, scope.as_deref())?;
        (id, secret, method, true)
    };
    let effective_secret = settings.client_secret.clone().or(secret.clone());

    let (state, verifier) = (random_token()?, random_token()? + &random_token()?);
    let mut params: Vec<(&str, String)> = vec![
        ("response_type", "code".into()),
        ("client_id", client_id.clone()),
        ("redirect_uri", redirect_uri.clone()),
        ("state", state.clone()),
        ("code_challenge", pkce_challenge(&verifier)),
        ("code_challenge_method", "S256".into()),
        ("resource", resource.clone()),
    ];
    if let Some(s) = &scope {
        params.push(("scope", s.clone()));
    }
    let q: Vec<String> = params.iter().map(|(k, v)| format!("{k}={}", sigv4::uri_encode(v))).collect();
    let sep = if d.authorization_endpoint.contains('?') { '&' } else { '?' };
    let auth_url = format!("{}{sep}{}", d.authorization_endpoint, q.join("&"));
    open(&auth_url);

    let p = wait_for_callback(&listener, timeout)?;
    if p.get("state") != Some(&state) {
        return Err("the sign-in reply did not match this attempt (state differs); nothing was saved".into());
    }
    if let Some(e) = p.get("error") {
        return Err(if e == "access_denied" {
            "sign-in was cancelled in the browser".into()
        } else {
            format!("sign-in failed: {e} {}", p.get("error_description").map(String::as_str).unwrap_or(""))
                .trim()
                .to_string()
        });
    }
    match p.get("iss") {
        Some(iss) if iss.trim_end_matches('/') != d.issuer => {
            return Err(format!("the sign-in reply came from {iss}, not {}; nothing was saved", d.issuer))
        }
        None if d.iss_in_response => {
            return Err("the sign-in reply did not say which server sent it (iss); nothing was saved".into())
        }
        _ => {}
    }
    let code = p.get("code").filter(|c| !c.is_empty()).ok_or("the sign-in reply has no code")?.clone();

    let mut form: Vec<(&str, &str)> = vec![
        ("grant_type", "authorization_code"),
        ("code", &code),
        ("redirect_uri", &redirect_uri),
        ("code_verifier", &verifier),
        ("resource", &resource),
    ];
    let headers = client_auth(&client_id, effective_secret.as_deref(), &method, &mut form);
    let r = http::post_form(&d.token_endpoint, &headers, &form, 30)
        .map_err(|e| format!("the token request failed: {e}"))?;
    let mut e = Entry {
        server: name.to_string(),
        issuer: d.issuer.clone(),
        authorization_endpoint: d.authorization_endpoint.clone(),
        token_endpoint: d.token_endpoint.clone(),
        revocation_endpoint: d.revocation_endpoint.clone(),
        client_id,
        client_secret: secret,
        token_auth: method,
        registered,
        redirect_uri,
        scope: scope.clone().unwrap_or_default(),
        ..Default::default()
    };
    apply_tokens(&mut e, &r)?;
    let _lock = FileLock::take(lock_path(path))?;
    let mut store = Store::load(path)?;
    store.keys.remove(&resource);
    store.servers.insert(resource, e.clone());
    store.save(path)?;
    Ok(e)
}

/// Forget the server's tokens and registration, revoking them first where the server offers it. Returns whether
/// anything was kept, and whether the server confirmed the revocation.
pub fn logout(url: &str, settings: &OAuthSettings, path: &Path) -> Result<(bool, bool), String> {
    let resource = canonical_url(url);
    let _lock = FileLock::take(lock_path(path))?;
    let mut store = Store::load(path)?;
    let had_key = store.keys.remove(&resource).is_some();
    let Some(e) = store.servers.remove(&resource) else {
        if had_key {
            store.save(path)?;
        }
        return Ok((had_key, false));
    };
    let mut revoked = false;
    if let Some(endpoint) = &e.revocation_endpoint {
        revoked = true;
        let secret = settings.client_secret.clone().or(e.client_secret.clone());
        for (token, hint) in [(&e.refresh_token, "refresh_token"), (&e.access_token, "access_token")] {
            if token.is_empty() {
                continue;
            }
            let mut form: Vec<(&str, &str)> = vec![("token", token), ("token_type_hint", hint)];
            let headers = client_auth(&e.client_id, secret.as_deref(), &e.token_auth, &mut form);
            let agent = http::agent_for(endpoint, Some(30), None);
            let mut req = agent.post(endpoint);
            for (k, v) in &headers {
                req = req.set(k, v);
            }
            if req.send_form(&form).is_err() {
                revoked = false;
            }
        }
    }
    store.save(path)?;
    Ok((true, revoked))
}

// ------------------------------------------------------------------ at run time

/// How the person signs in to `name`, for error messages.
pub fn sign_in_hint(name: &str) -> String {
    format!("run `leeway mcp login {name}` (or use Sign in under MCP servers in the desktop app's settings)")
}

/// Where and how to sign in to the server `name`, whose `mcp_servers` entry is `entry`. An error says why there is
/// no sign-in to do: the server is off, local (stdio), or sends its own credentials.
pub fn sign_in_target(name: &str, entry: &Value) -> Result<(String, OAuthSettings), String> {
    use crate::client::{ServerSpec, Transport};
    let spec = match ServerSpec::parse(name, entry) {
        Ok(Some(s)) => s,
        Ok(None) => return Err(format!("{name} is turned off (\"enabled\": false)")),
        Err(e) => return Err(format!("{name}: {e}")),
    };
    match spec.transport {
        Transport::Http { url, oauth: Some(o), .. } => Ok((url, o)),
        Transport::Http { .. } => Err(format!(
            "{name} sends its own credentials (an Authorization header, or \"auth\": \"none\"), so there is no sign-in to do."
        )),
        Transport::Stdio { .. } => {
            Err(format!("{name} is a local (stdio) server; it takes credentials from its \"env\", not a sign-in."))
        }
    }
}

/// A server's credentials while Leeway runs: hands out the access token and renews it.
pub struct OAuth {
    pub name: String,
    pub resource: String,
    settings: OAuthSettings,
    path: PathBuf,
    cache: Mutex<Option<(String, u64)>>,
}

fn is_fresh(expires_at: u64) -> bool {
    expires_at == 0 || expires_at > now() + 60
}

impl OAuth {
    pub fn new(name: &str, url: &str, settings: OAuthSettings, path: PathBuf) -> OAuth {
        OAuth { name: name.into(), resource: canonical_url(url), settings, path, cache: Mutex::new(None) }
    }

    pub fn settings(&self) -> &OAuthSettings {
        &self.settings
    }

    /// The access token to send, renewed if it is about to run out. `Ok(None)`: not signed in.
    pub fn token(&self) -> Result<Option<String>, String> {
        if let Some((t, exp)) = self.cache.lock().ok().and_then(|c| c.clone()) {
            if is_fresh(exp) {
                return Ok(Some(t));
            }
        }
        let store = Store::load(&self.path)?;
        if let Some(k) = store.keys.get(&self.resource).filter(|k| !k.is_empty()) {
            self.remember(k, 0);
            return Ok(Some(k.clone()));
        }
        let Some(e) = store.servers.get(&self.resource).filter(|e| e.signed_in()) else {
            return Ok(None);
        };
        if is_fresh(e.expires_at) {
            self.remember(&e.access_token, e.expires_at);
            return Ok(Some(e.access_token.clone()));
        }
        let rejected = e.access_token.clone();
        self.renew(&rejected).map(Some)
    }

    fn remember(&self, token: &str, exp: u64) {
        if let Ok(mut c) = self.cache.lock() {
            *c = Some((token.to_string(), exp));
        }
    }

    /// A new access token after `rejected` stopped working (expired, or refused with 401).
    pub fn renew(&self, rejected: &str) -> Result<String, String> {
        if let Ok(mut c) = self.cache.lock() {
            *c = None;
        }
        let _lock = FileLock::take(lock_path(&self.path))?;
        let mut store = Store::load(&self.path)?;
        if let Some(k) = store.keys.get(&self.resource).filter(|k| !k.is_empty()) {
            // A key changed by another process since this one read it is tried; the same key again is refused.
            if k != rejected {
                self.remember(k, 0);
                return Ok(k.clone());
            }
            return Err(format!(
                "{} refused its API key: give a new one, or sign in instead ({})",
                self.name,
                sign_in_hint(&self.name)
            ));
        }
        let Some(e) = store.servers.get_mut(&self.resource) else {
            return Err(format!("{} asks for sign-in: {}", self.name, sign_in_hint(&self.name)));
        };
        // Another process may have renewed it already.
        if e.signed_in() && e.access_token != rejected && is_fresh(e.expires_at) {
            self.remember(&e.access_token, e.expires_at);
            return Ok(e.access_token.clone());
        }
        if e.refresh_token.is_empty() {
            e.access_token.clear();
            store.save(&self.path)?;
            return Err(format!("the sign-in to {} has ended: {}", self.name, sign_in_hint(&self.name)));
        }
        let refresh = e.refresh_token.clone();
        let client_id = self.settings.client_id.clone().unwrap_or_else(|| e.client_id.clone());
        let secret = self.settings.client_secret.clone().or(e.client_secret.clone());
        let method = e.token_auth.clone();
        let mut form: Vec<(&str, &str)> =
            vec![("grant_type", "refresh_token"), ("refresh_token", &refresh), ("resource", &self.resource)];
        let headers = client_auth(&client_id, secret.as_deref(), &method, &mut form);
        match http::post_form(&e.token_endpoint, &headers, &form, 30) {
            Ok(r) => {
                apply_tokens(e, &r)?;
                let (t, exp) = (e.access_token.clone(), e.expires_at);
                store.save(&self.path)?;
                self.remember(&t, exp);
                Ok(t)
            }
            Err(leeway_core::provider::ProviderError::Http { status, body, .. }) if (400..500).contains(&status) => {
                let code =
                    serde_json::from_str::<Value>(&body).ok().and_then(|v| v["error"].as_str().map(str::to_string));
                e.access_token.clear();
                e.refresh_token.clear();
                store.save(&self.path)?;
                Err(format!(
                    "the sign-in to {} has ended{}: {}",
                    self.name,
                    code.map(|c| format!(" ({c})")).unwrap_or_default(),
                    sign_in_hint(&self.name)
                ))
            }
            Err(err) => Err(format!("could not renew the sign-in to {}: {err}", self.name)),
        }
    }

    /// Remember a scope the server asked for in `403 insufficient_scope`, for the next sign-in.
    pub fn want_scope(&self, scope: &str) {
        let Ok(_lock) = FileLock::take(lock_path(&self.path)) else {
            return;
        };
        let Ok(mut store) = Store::load(&self.path) else {
            return;
        };
        if let Some(e) = store.servers.get_mut(&self.resource) {
            e.wanted_scope = union(e.wanted_scope.as_deref(), Some(scope));
            let _ = store.save(&self.path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_api_key_is_sent_instead_of_a_sign_in() {
        // Saved keys are encrypted; a key in the environment keeps the test off the real keychain.
        std::env::set_var("LEEWAY_VAULT_KEY", "11".repeat(32));
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("mcp.json");
        let url = "https://API.example.com/mcp/v1";
        assert!(set_api_key(url, Some("two words"), &path).is_err());
        set_api_key(url, Some("  k1 \n"), &path).unwrap();
        let store = Store::load(&path).unwrap();
        assert_eq!(store.key("https://api.example.com/mcp/v1"), Some("k1"));
        assert!(store.signed_in(url) && store.get(url).is_none());
        let o = OAuth::new("docs", url, OAuthSettings::default(), path.clone());
        assert_eq!(o.token().unwrap().as_deref(), Some("k1"));
        // The same key refused again is an error; a key changed meanwhile is tried.
        assert!(o.renew("k1").unwrap_err().contains("refused its API key"));
        set_api_key(url, Some("k2"), &path).unwrap();
        assert_eq!(o.renew("k1").unwrap(), "k2");
        // Signing out forgets the key.
        assert_eq!(logout(url, &OAuthSettings::default(), &path).unwrap(), (true, false));
        assert!(!Store::load(&path).unwrap().signed_in(url));
        assert_eq!(logout(url, &OAuthSettings::default(), &path).unwrap(), (false, false));
        set_api_key(url, Some("k3"), &path).unwrap();
        set_api_key(url, None, &path).unwrap();
        assert!(Store::load(&path).unwrap().keys.is_empty());
    }

    #[test]
    fn challenges_are_read() {
        let c = parse_challenge(
            r#"Bearer resource_metadata="https://a.example/.well-known/oauth-protected-resource", scope="read write""#,
        )
        .unwrap();
        assert_eq!(c.resource_metadata.as_deref(), Some("https://a.example/.well-known/oauth-protected-resource"));
        assert_eq!(c.scope.as_deref(), Some("read write"));
        let c = parse_challenge(r#"Basic realm="x", Bearer error="insufficient_scope", scope="admin""#).unwrap();
        assert_eq!(c.error.as_deref(), Some("insufficient_scope"));
        assert_eq!(c.scope.as_deref(), Some("admin"));
        assert!(parse_challenge(r#"Basic realm="bearer""#).is_none());
        assert_eq!(parse_challenge("Bearer").unwrap(), Challenge::default());
        assert_eq!(parse_challenge(r#"bearer error=invalid_token"#).unwrap().error.as_deref(), Some("invalid_token"));
    }

    #[test]
    fn addresses() {
        assert_eq!(canonical_url("HTTPS://Mcp.Example.com/"), "https://mcp.example.com");
        assert_eq!(canonical_url("https://mcp.example.com/mcp#x"), "https://mcp.example.com/mcp");
        assert_eq!(
            resource_metadata_urls("https://h.example/public/mcp"),
            [
                "https://h.example/.well-known/oauth-protected-resource/public/mcp",
                "https://h.example/.well-known/oauth-protected-resource"
            ]
        );
        assert_eq!(
            resource_metadata_urls("https://h.example"),
            ["https://h.example/.well-known/oauth-protected-resource"]
        );
        assert_eq!(
            authorization_metadata_urls("https://auth.example/tenant1"),
            [
                "https://auth.example/.well-known/oauth-authorization-server/tenant1",
                "https://auth.example/.well-known/openid-configuration/tenant1",
                "https://auth.example/tenant1/.well-known/openid-configuration"
            ]
        );
        assert_eq!(authorization_metadata_urls("https://auth.example").len(), 2);
        assert_eq!(union(Some("a b"), Some("b c")).as_deref(), Some("a b c"));
    }

    #[test]
    fn store_is_private() {
        // Saved sign-ins are encrypted; a key in the environment keeps the test off the real keychain.
        std::env::set_var("LEEWAY_VAULT_KEY", "11".repeat(32));
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("auth/mcp.json");
        let mut s = Store::default();
        s.servers
            .insert(canonical_url("https://x.example/mcp"), Entry { access_token: "t".into(), ..Default::default() });
        s.save(&p).unwrap();
        assert!(Store::load(&p).unwrap().get("https://X.example/mcp").unwrap().signed_in());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
        }
    }
}
