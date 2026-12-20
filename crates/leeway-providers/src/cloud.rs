//! Sign-in for the cloud providers: Google Application Default Credentials (Vertex), Microsoft Entra ID (Azure)
//! and AWS credentials (Bedrock). Each provider settles credentials the way that cloud's own tools do, so a person
//! already signed in with `gcloud`, `az` or `aws` needs nothing more.

use crate::http;
use base64::Engine;
use leeway_core::provider::ProviderError;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// A bearer token and when to fetch a new one.
#[derive(Default)]
pub struct TokenCache(Mutex<Option<(String, Instant)>>);

impl TokenCache {
    /// The cached token, or a new one from `fetch` (which returns the token and how long it lasts).
    pub fn get(&self, fetch: impl FnOnce() -> Result<(String, Duration), String>) -> Result<String, ProviderError> {
        let mut slot = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((t, until)) = slot.as_ref() {
            if Instant::now() < *until {
                return Ok(t.clone());
            }
        }
        let (token, lasts) = fetch().map_err(ProviderError::Other)?;
        // Renew five minutes early.
        let until = Instant::now() + lasts.saturating_sub(Duration::from_secs(300)).max(Duration::from_secs(30));
        *slot = Some((token.clone(), until));
        Ok(token)
    }

    /// Forget the token, after the API turned it down.
    pub fn clear(&self) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    /// Run `call` with a token; if the API turns the token down (401), fetch a fresh one and try once more.
    pub fn with<T>(
        &self,
        fetch: fn() -> Result<(String, Duration), String>,
        mut call: impl FnMut(String) -> Result<T, ProviderError>,
    ) -> Result<T, ProviderError> {
        match call(self.get(fetch)?) {
            Err(ProviderError::Http { status: 401, .. }) => {
                self.clear();
                call(self.get(fetch)?)
            }
            r => r,
        }
    }
}

/// Run a cloud command-line tool and return its standard output, or why it failed.
pub fn run_cli(program: &str, args: &[&str]) -> Result<String, String> {
    let out = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("could not run {program}: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!("{program} {} failed: {}", args.join(" "), err.trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

pub fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn home() -> PathBuf {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_default()
}

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

/// A provider setting: `config.extra[section][key]`, else the first environment variable set.
pub fn setting(config: &leeway_core::Config, section: &str, key: &str, envs: &[&str]) -> Option<String> {
    config
        .extra
        .get(section)
        .and_then(|s| s.get(key))
        .and_then(Value::as_str)
        .map(str::to_string)
        .filter(|s| !s.trim().is_empty())
        .or_else(|| envs.iter().find_map(|e| env(e)))
}

// ---------------------------------------------------------------- Google

pub const GOOGLE_SCOPE: &str = "https://www.googleapis.com/auth/cloud-platform";

/// The Application Default Credentials file, if there is one.
pub fn google_adc_file() -> Option<PathBuf> {
    if let Some(p) = env("GOOGLE_APPLICATION_CREDENTIALS") {
        return Some(PathBuf::from(p));
    }
    let base = match std::env::var_os("CLOUDSDK_CONFIG") {
        Some(d) => PathBuf::from(d),
        None if cfg!(windows) => std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_default().join("gcloud"),
        None => home().join(".config").join("gcloud"),
    };
    let f = base.join("application_default_credentials.json");
    f.is_file().then_some(f)
}

fn pem_body(pem: &str) -> Result<Vec<u8>, String> {
    let b64: String = pem.lines().filter(|l| !l.starts_with("-----")).collect::<Vec<_>>().join("");
    base64::engine::general_purpose::STANDARD.decode(b64.trim()).map_err(|e| format!("unreadable private key: {e}"))
}

fn b64url(data: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(data)
}

/// A JWT signed with RS256 by the PKCS#8 PEM key, as service accounts sign their token requests.
pub fn rs256_jwt(claims: &Value, pem: &str, key_id: Option<&str>) -> Result<String, String> {
    let mut header = json!({"alg": "RS256", "typ": "JWT"});
    if let Some(k) = key_id {
        header["kid"] = json!(k);
    }
    let signing_input = format!("{}.{}", b64url(header.to_string().as_bytes()), b64url(claims.to_string().as_bytes()));
    let der = pem_body(pem)?;
    let key = ring::signature::RsaKeyPair::from_pkcs8(&der).map_err(|e| format!("unusable private key: {e}"))?;
    let mut sig = vec![0u8; key.public().modulus_len()];
    key.sign(&ring::signature::RSA_PKCS1_SHA256, &ring::rand::SystemRandom::new(), signing_input.as_bytes(), &mut sig)
        .map_err(|_| "signing failed".to_string())?;
    Ok(format!("{signing_input}.{}", b64url(&sig)))
}

fn token_from(v: &Value) -> Result<(String, Duration), String> {
    let t = v.get("access_token").and_then(Value::as_str).ok_or_else(|| format!("no access_token in {v}"))?;
    let lasts = v.get("expires_in").and_then(Value::as_u64).unwrap_or(3600);
    Ok((t.to_string(), Duration::from_secs(lasts)))
}

/// A Google access token for the cloud-platform scope: from the credentials file (service account or `gcloud auth
/// application-default login`), else `gcloud auth print-access-token`, else the metadata server on Google Cloud.
pub fn google_token() -> Result<(String, Duration), String> {
    let mut why = vec![];
    if let Some(path) = google_adc_file() {
        match google_token_from_file(&path) {
            Ok(t) => return Ok(t),
            Err(e) => why.push(format!("{}: {e}", path.display())),
        }
    }
    match run_cli("gcloud", &["auth", "print-access-token"]) {
        Ok(t) if !t.is_empty() => return Ok((t, Duration::from_secs(45 * 60))),
        Ok(_) => why.push("gcloud printed no token".into()),
        Err(e) => why.push(e),
    }
    let url = "http://metadata.google.internal/computeMetadata/v1/instance/service-accounts/default/token";
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(2)).build();
    match agent.get(url).set("Metadata-Flavor", "Google").call() {
        Ok(r) => return r.into_json::<Value>().map_err(|e| e.to_string()).and_then(|v| token_from(&v)),
        Err(e) => why.push(format!("metadata server: {e}")),
    }
    Err(format!(
        "no Google credentials. Run `gcloud auth application-default login`, or set GOOGLE_APPLICATION_CREDENTIALS to a \
         service account key file. Tried: {}",
        why.join("; ")
    ))
}

fn google_token_from_file(path: &std::path::Path) -> Result<(String, Duration), String> {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(path).map_err(|e| e.to_string())?)
        .map_err(|e| format!("not JSON: {e}"))?;
    match v.get("type").and_then(Value::as_str).unwrap_or("") {
        "service_account" => {
            let email = v["client_email"].as_str().ok_or("no client_email")?;
            let key = v["private_key"].as_str().ok_or("no private_key")?;
            let token_uri = v["token_uri"].as_str().unwrap_or("https://oauth2.googleapis.com/token");
            let now = now_secs();
            let claims = json!({"iss": email, "scope": GOOGLE_SCOPE, "aud": token_uri, "iat": now, "exp": now + 3600});
            let jwt = rs256_jwt(&claims, key, v["private_key_id"].as_str())?;
            let form = [("grant_type", "urn:ietf:params:oauth:grant-type:jwt-bearer"), ("assertion", jwt.as_str())];
            let r = http::post_form(token_uri, &[], &form, 30).map_err(|e| e.to_string())?;
            token_from(&r)
        }
        "authorized_user" => {
            let form = [
                ("grant_type", "refresh_token"),
                ("client_id", v["client_id"].as_str().ok_or("no client_id")?),
                ("client_secret", v["client_secret"].as_str().ok_or("no client_secret")?),
                ("refresh_token", v["refresh_token"].as_str().ok_or("no refresh_token")?),
            ];
            let uri = v["token_uri"].as_str().unwrap_or("https://oauth2.googleapis.com/token");
            let r = http::post_form(uri, &[], &form, 30).map_err(|e| e.to_string())?;
            token_from(&r)
        }
        other => Err(format!("credentials of type {other:?} are not supported here; gcloud is tried next")),
    }
}

/// The Google Cloud project: the setting, the environment, the credentials file, then gcloud's default.
pub fn google_project(config: &leeway_core::Config) -> Option<String> {
    if let Some(p) = setting(
        config,
        "vertex",
        "project",
        &["GOOGLE_CLOUD_PROJECT", "ANTHROPIC_VERTEX_PROJECT_ID", "GCLOUD_PROJECT", "CLOUDSDK_CORE_PROJECT"],
    ) {
        return Some(p);
    }
    if let Some(v) = google_adc_file()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
    {
        if let Some(p) = v.get("project_id").or_else(|| v.get("quota_project_id")).and_then(Value::as_str) {
            return Some(p.to_string());
        }
    }
    run_cli("gcloud", &["config", "get-value", "project"]).ok().filter(|p| !p.is_empty() && p != "(unset)")
}

// ---------------------------------------------------------------- Azure

pub const AZURE_SCOPE: &str = "https://cognitiveservices.azure.com/.default";

/// A Microsoft Entra ID token for Azure OpenAI: a service principal from AZURE_TENANT_ID, AZURE_CLIENT_ID and
/// AZURE_CLIENT_SECRET, else the Azure CLI's sign-in (`az login`).
pub fn azure_token() -> Result<(String, Duration), String> {
    let mut why = vec![];
    if let (Some(tenant), Some(id), Some(secret)) =
        (env("AZURE_TENANT_ID"), env("AZURE_CLIENT_ID"), env("AZURE_CLIENT_SECRET"))
    {
        let authority = env("AZURE_AUTHORITY_HOST").unwrap_or_else(|| "https://login.microsoftonline.com".into());
        let url = format!("{}/{tenant}/oauth2/v2.0/token", authority.trim_end_matches('/'));
        let form = [
            ("grant_type", "client_credentials"),
            ("client_id", &id),
            ("client_secret", &secret),
            ("scope", AZURE_SCOPE),
        ];
        match http::post_form(&url, &[], &form, 30) {
            Ok(v) => return token_from(&v),
            Err(e) => why.push(format!("service principal: {e}")),
        }
    }
    match run_cli(
        "az",
        &["account", "get-access-token", "--resource", "https://cognitiveservices.azure.com", "--output", "json"],
    ) {
        Ok(out) => {
            let v: Value = serde_json::from_str(&out).map_err(|e| format!("az printed something unexpected: {e}"))?;
            let t = v["accessToken"].as_str().ok_or("az printed no accessToken")?;
            let lasts = v["expires_on"].as_u64().map(|e| e.saturating_sub(now_secs())).unwrap_or(3000);
            return Ok((t.to_string(), Duration::from_secs(lasts)));
        }
        Err(e) => why.push(e),
    }
    Err(format!(
        "no Azure credentials. Set AZURE_OPENAI_API_KEY, run `az login`, or set AZURE_TENANT_ID, AZURE_CLIENT_ID and \
         AZURE_CLIENT_SECRET. Tried: {}",
        why.join("; ")
    ))
}

// ---------------------------------------------------------------- AWS

/// AWS credentials for signing requests.
#[derive(Clone, Debug, PartialEq)]
pub struct AwsCreds {
    pub access_key: String,
    pub secret_key: String,
    pub session_token: Option<String>,
}

/// Sections of an AWS ini file (`~/.aws/credentials` or `~/.aws/config`).
pub fn ini_section(text: &str, names: &[&str]) -> Option<std::collections::HashMap<String, String>> {
    let mut cur: Option<String> = None;
    let mut found: Option<std::collections::HashMap<String, String>> = None;
    for line in text.lines() {
        let l = line.trim();
        if l.starts_with('#') || l.starts_with(';') || l.is_empty() {
            continue;
        }
        if l.starts_with('[') && l.ends_with(']') {
            if found.is_some() {
                break;
            }
            cur = Some(l[1..l.len() - 1].trim().to_string());
            if names.iter().any(|n| Some(n.to_string()) == cur) {
                found = Some(Default::default());
            }
            continue;
        }
        if let (Some(map), Some((k, v))) = (found.as_mut(), l.split_once('=')) {
            map.insert(k.trim().to_lowercase(), v.trim().to_string());
        }
    }
    let _ = cur;
    found
}

fn aws_dir() -> PathBuf {
    home().join(".aws")
}

pub fn aws_profile(config: &leeway_core::Config) -> String {
    setting(config, "bedrock", "profile", &["AWS_PROFILE", "AWS_DEFAULT_PROFILE"]).unwrap_or_else(|| "default".into())
}

/// The AWS region: the setting, the environment, the profile's config, else us-east-1.
pub fn aws_region(config: &leeway_core::Config) -> String {
    if let Some(r) = setting(config, "bedrock", "region", &["AWS_REGION", "AWS_DEFAULT_REGION"]) {
        return r;
    }
    let profile = aws_profile(config);
    let path = env("AWS_CONFIG_FILE").map(PathBuf::from).unwrap_or_else(|| aws_dir().join("config"));
    let section = format!("profile {profile}");
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| ini_section(&t, &[&section, &profile]))
        .and_then(|m| m.get("region").cloned())
        .unwrap_or_else(|| "us-east-1".into())
}

/// AWS credentials: the environment, the profile's keys in `~/.aws/credentials`, else the AWS CLI's own
/// resolution (`aws configure export-credentials`), which covers SSO, roles and every other kind of sign-in.
pub fn aws_creds(config: &leeway_core::Config) -> Result<(AwsCreds, Duration), String> {
    if let (Some(a), Some(s)) = (env("AWS_ACCESS_KEY_ID"), env("AWS_SECRET_ACCESS_KEY")) {
        return Ok((
            AwsCreds { access_key: a, secret_key: s, session_token: env("AWS_SESSION_TOKEN") },
            Duration::from_secs(3600),
        ));
    }
    let profile = aws_profile(config);
    let path = env("AWS_SHARED_CREDENTIALS_FILE").map(PathBuf::from).unwrap_or_else(|| aws_dir().join("credentials"));
    if let Some(m) = std::fs::read_to_string(path).ok().and_then(|t| ini_section(&t, &[&profile])) {
        if let (Some(a), Some(s)) = (m.get("aws_access_key_id"), m.get("aws_secret_access_key")) {
            let creds = AwsCreds {
                access_key: a.clone(),
                secret_key: s.clone(),
                session_token: m.get("aws_session_token").cloned(),
            };
            return Ok((creds, Duration::from_secs(3600)));
        }
    }
    let out = run_cli("aws", &["configure", "export-credentials", "--profile", &profile, "--format", "process"])
        .map_err(|e| {
            format!(
            "no AWS credentials. Set AWS_ACCESS_KEY_ID and AWS_SECRET_ACCESS_KEY, set AWS_BEARER_TOKEN_BEDROCK to a \
             Bedrock API key, or sign in with the AWS CLI (`aws sso login` or `aws configure`). Tried the AWS CLI: {e}"
        )
        })?;
    let v: Value = serde_json::from_str(&out).map_err(|e| format!("aws printed something unexpected: {e}"))?;
    let creds = AwsCreds {
        access_key: v["AccessKeyId"].as_str().ok_or("aws printed no AccessKeyId")?.to_string(),
        secret_key: v["SecretAccessKey"].as_str().ok_or("aws printed no SecretAccessKey")?.to_string(),
        session_token: v["SessionToken"].as_str().map(str::to_string),
    };
    Ok((creds, Duration::from_secs(15 * 60)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ini_sections() {
        let text =
            "[default]\nregion = us-west-2\n\n[profile dev]\nregion=eu-west-1\naws_access_key_id = AK\n[other]\nx=1";
        assert_eq!(ini_section(text, &["profile dev"]).unwrap()["region"], "eu-west-1");
        assert_eq!(ini_section(text, &["default"]).unwrap()["region"], "us-west-2");
        assert!(ini_section(text, &["missing"]).is_none());
    }

    #[test]
    fn token_cache_reuses_until_expiry() {
        let c = TokenCache::default();
        assert_eq!(c.get(|| Ok(("a".into(), Duration::from_secs(3600)))).unwrap(), "a");
        assert_eq!(c.get(|| Ok(("b".into(), Duration::from_secs(3600)))).unwrap(), "a");
        c.clear();
        assert_eq!(c.get(|| Ok(("b".into(), Duration::from_secs(3600)))).unwrap(), "b");
        assert!(c.get(|| Err("x".into())).is_ok());
    }

    #[test]
    fn rs256_jwt_verifies() {
        // A throwaway key made for this test, when openssl is installed.
        let Ok(out) = std::process::Command::new("openssl")
            .args(["genpkey", "-algorithm", "RSA", "-pkeyopt", "rsa_keygen_bits:2048"])
            .output()
        else {
            return;
        };
        let pem = String::from_utf8(out.stdout).unwrap();
        let pem = pem.as_str();
        let jwt = rs256_jwt(&json!({"iss": "a@b", "iat": 1}), pem, Some("k1")).unwrap();
        let parts: Vec<&str> = jwt.split('.').collect();
        assert_eq!(parts.len(), 3);
        let header: Value =
            serde_json::from_slice(&base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(parts[0]).unwrap())
                .unwrap();
        assert_eq!(header, json!({"alg": "RS256", "typ": "JWT", "kid": "k1"}));
        let der = pem_body(pem).unwrap();
        let kp = ring::signature::RsaKeyPair::from_pkcs8(&der).unwrap();
        use ring::signature::KeyPair;
        let public = ring::signature::UnparsedPublicKey::new(
            &ring::signature::RSA_PKCS1_2048_8192_SHA256,
            kp.public_key().as_ref(),
        );
        let sig = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(parts[2]).unwrap();
        public.verify(format!("{}.{}", parts[0], parts[1]).as_bytes(), &sig).unwrap();
    }
}
