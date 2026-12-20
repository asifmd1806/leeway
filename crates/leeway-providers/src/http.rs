//! Blocking JSON POST with error mapping.

use leeway_core::provider::ProviderError;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::sync::{OnceLock, RwLock};
use std::time::Duration;

fn key_overrides() -> &'static RwLock<HashMap<String, String>> {
    static KEYS: OnceLock<RwLock<HashMap<String, String>>> = OnceLock::new();
    KEYS.get_or_init(|| RwLock::new(HashMap::new()))
}

/// Give the key for `env_name` from memory instead of the environment, for embedders such as the desktop app that
/// keep keys themselves. The key never enters the process environment, so bash commands cannot see it. `None` or an
/// empty key removes the override.
pub fn set_api_key(env_name: &str, key: Option<String>) {
    let mut keys = key_overrides().write().unwrap_or_else(|e| e.into_inner());
    match key.filter(|k| !k.trim().is_empty()) {
        Some(k) => {
            keys.insert(env_name.to_string(), k.trim().to_string());
        }
        None => {
            keys.remove(env_name);
        }
    }
}

/// The API key: a key set with [`set_api_key`], else the environment variable `env_name`.
pub fn api_key(env_name: &str) -> Option<String> {
    if let Some(k) = key_overrides().read().unwrap_or_else(|e| e.into_inner()).get(env_name) {
        return Some(k.clone());
    }
    std::env::var(env_name).ok().filter(|v| !v.trim().is_empty())
}

/// The extra headers in `headers` with their values filled in: `$NAME` as the whole value, or `${NAME}` anywhere in
/// it (`Bearer ${TOKEN}`), is the key saved under NAME, else that environment variable; a header naming a variable
/// that is unset is left out.
pub fn extra_headers(headers: &BTreeMap<String, String>) -> Vec<(String, String)> {
    let is_name = |n: &str| !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    headers
        .iter()
        .filter(|(k, _)| !k.trim().is_empty())
        .filter_map(|(k, v)| {
            let v = v.trim();
            let value = match v.strip_prefix('$') {
                Some(name) if is_name(name) => api_key(name)?,
                _ => {
                    let mut out = String::new();
                    let mut rest = v;
                    while let Some(i) = rest.find("${") {
                        let Some(j) = rest[i + 2..].find('}') else { break };
                        let name = &rest[i + 2..i + 2 + j];
                        out.push_str(&rest[..i]);
                        if is_name(name) {
                            out.push_str(&api_key(name)?);
                        } else {
                            out.push_str(&rest[i..i + 3 + j]);
                        }
                        rest = &rest[i + 3 + j..];
                    }
                    out.push_str(rest);
                    out
                }
            };
            Some((k.trim().to_string(), value))
        })
        .collect()
}

/// `headers` followed by `extra`, as the request functions take them.
pub fn with_extra<'a>(mut headers: Vec<(&'a str, String)>, extra: &'a [(String, String)]) -> Vec<(&'a str, String)> {
    for (k, v) in extra {
        headers.retain(|(h, _)| !h.eq_ignore_ascii_case(k));
        headers.push((k.as_str(), v.clone()));
    }
    headers
}

/// An HTTP agent for `url`, through the proxy the environment names. `overall_s` bounds the whole request;
/// `read_s` bounds each wait for data (for streams, which may run longer than any overall limit).
pub fn agent_for(url: &str, overall_s: Option<u64>, read_s: Option<u64>) -> ureq::Agent {
    let mut builder = ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(30));
    if let Some(t) = overall_s {
        builder = builder.timeout(Duration::from_secs(t.max(1)));
    }
    if let Some(t) = read_s {
        builder = builder.timeout_read(Duration::from_secs(t.max(1)));
    }
    if let Some(proxy) = proxy_for(url).and_then(|p| ureq::Proxy::new(p).ok()) {
        builder = builder.proxy(proxy);
    }
    builder.build()
}

/// An error status or a transport failure, as a [`ProviderError`].
pub fn map_error(e: ureq::Error) -> ProviderError {
    match e {
        ureq::Error::Status(status, resp) => {
            let retry_after = resp.header("retry-after").and_then(|v| v.trim().parse::<f64>().ok());
            let body = resp.into_string().unwrap_or_default();
            ProviderError::Http { status, body, retry_after }
        }
        ureq::Error::Transport(t) => ProviderError::Network(t.to_string()),
    }
}

fn parse_body(resp: ureq::Response) -> Result<Value, ProviderError> {
    let text = resp.into_string().map_err(|e| ProviderError::Network(format!("reading the response: {e}")))?;
    serde_json::from_str(&text).map_err(|e| {
        let short: String = text.chars().take(500).collect();
        ProviderError::Other(format!("the API returned a response that could not be parsed ({e}): {short}"))
    })
}

pub fn post_json(url: &str, headers: &[(&str, String)], body: &Value, timeout_s: u64) -> Result<Value, ProviderError> {
    let agent = agent_for(url, Some(timeout_s), None);
    let mut req = agent.post(url).set("Content-Type", "application/json");
    for (k, v) in headers {
        req = req.set(k, v);
    }
    req.send_json(body.clone()).map_err(map_error).and_then(parse_body)
}

/// POST a form (`application/x-www-form-urlencoded`), for OAuth token endpoints.
pub fn post_form(
    url: &str,
    headers: &[(&str, String)],
    form: &[(&str, &str)],
    timeout_s: u64,
) -> Result<Value, ProviderError> {
    let agent = agent_for(url, Some(timeout_s), None);
    let mut req = agent.post(url).set("Accept", "application/json");
    for (k, v) in headers {
        req = req.set(k, v);
    }
    req.send_form(form).map_err(map_error).and_then(parse_body)
}

/// GET a JSON document.
pub fn get_json(url: &str, headers: &[(&str, String)], timeout_s: u64) -> Result<Value, ProviderError> {
    let agent = agent_for(url, Some(timeout_s), None);
    let mut req = agent.get(url).set("Accept", "application/json");
    for (k, v) in headers {
        req = req.set(k, v);
    }
    req.call().map_err(map_error).and_then(parse_body)
}

pub fn base_url(configured: Option<&String>, default: &str) -> String {
    configured.map(|s| s.as_str()).unwrap_or(default).trim_end_matches('/').to_string()
}

fn env_any(names: &[&str]) -> Option<String> {
    names.iter().find_map(|n| std::env::var(n).ok()).filter(|v| !v.trim().is_empty())
}

/// The proxy for `url` from HTTPS_PROXY / HTTP_PROXY / ALL_PROXY, unless NO_PROXY names its host.
pub fn proxy_for(url: &str) -> Option<String> {
    let https = url.starts_with("https://");
    let proxy = if https {
        env_any(&["HTTPS_PROXY", "https_proxy", "ALL_PROXY", "all_proxy"])
    } else {
        env_any(&["HTTP_PROXY", "http_proxy", "ALL_PROXY", "all_proxy"])
    };
    choose_proxy(url, proxy, env_any(&["NO_PROXY", "no_proxy"]).as_deref())
}

/// `proxy`, unless `no_proxy` (comma-separated hosts, domain suffixes or `*`) covers the host of `url`.
pub fn choose_proxy(url: &str, proxy: Option<String>, no_proxy: Option<&str>) -> Option<String> {
    let proxy = proxy?;
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    let authority = rest.split('/').next().unwrap_or("");
    let host_port = authority.rsplit_once('@').map(|(_, h)| h).unwrap_or(authority);
    let host = if let Some(v6) = host_port.strip_prefix('[') {
        v6.split(']').next().unwrap_or("")
    } else {
        host_port.split(':').next().unwrap_or("")
    }
    .to_lowercase();
    for entry in no_proxy.unwrap_or("").split(',').map(|e| e.trim().to_lowercase()) {
        if entry == "*" {
            return None;
        }
        let bare = entry.split(':').next().unwrap_or("").trim_start_matches('*').trim_start_matches('.');
        if !bare.is_empty() && (host == bare || host.ends_with(&format!(".{bare}"))) {
            return None;
        }
    }
    Some(proxy)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_set_in_memory_win_over_the_environment() {
        let name = "LEEWAY_TEST_ONLY_KEY_7f3a";
        assert_eq!(api_key(name), None);
        set_api_key(name, Some(" k1 ".into()));
        assert_eq!(api_key(name).as_deref(), Some("k1"));
        assert!(std::env::var(name).is_err(), "the key must not enter the environment");
        set_api_key(name, Some(String::new()));
        assert_eq!(api_key(name), None);
    }

    #[test]
    fn extra_headers_read_variables() {
        let name = "LEEWAY_TEST_ONLY_HEADER_9c1d";
        set_api_key(name, Some("tenant-7".into()));
        let mut h = BTreeMap::new();
        h.insert("X-Team".to_string(), " platform ".to_string());
        h.insert("X-Tenant".to_string(), format!("${name}"));
        h.insert("X-Missing".to_string(), "$LEEWAY_TEST_ONLY_UNSET_44".to_string());
        h.insert("Authorization".to_string(), format!("Bearer ${{{name}}} and ${{not a name}}"));
        h.insert("X-Missing-Inside".to_string(), "a ${LEEWAY_TEST_ONLY_UNSET_44} b".to_string());
        let got = extra_headers(&h);
        assert_eq!(
            got,
            vec![
                ("Authorization".to_string(), "Bearer tenant-7 and ${not a name}".to_string()),
                ("X-Team".to_string(), "platform".to_string()),
                ("X-Tenant".to_string(), "tenant-7".to_string())
            ]
        );
        let merged = with_extra(vec![("Authorization", "Bearer a".to_string()), ("x-team", "old".to_string())], &got);
        assert_eq!(merged.iter().filter(|(k, _)| k.eq_ignore_ascii_case("x-team")).count(), 1);
        assert_eq!(merged[0].0, "Authorization");
        set_api_key(name, None);
    }

    #[test]
    fn no_proxy_is_honoured() {
        let p = || Some("http://proxy:3128".to_string());
        assert_eq!(choose_proxy("http://127.0.0.1:11434/v1", p(), Some("localhost,127.0.0.1")), None);
        assert_eq!(choose_proxy("https://api.example.com/v1", p(), Some(".example.com")), None);
        assert_eq!(choose_proxy("https://api.example.com/v1", p(), Some("*")), None);
        assert_eq!(choose_proxy("https://api.other.com/v1", p(), Some("example.com")), p());
        assert_eq!(choose_proxy("https://api.other.com/v1", None, None), None);
    }
}
