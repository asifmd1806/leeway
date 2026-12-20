//! AWS Signature Version 4, for signing Bedrock requests.

use crate::cloud::AwsCreds;
use ring::{digest, hmac};

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn sha256_hex(data: &[u8]) -> String {
    hex(digest::digest(&digest::SHA256, data).as_ref())
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> Vec<u8> {
    hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, key), data).as_ref().to_vec()
}

/// Percent-encode everything but the unreserved characters, as SigV4 asks.
pub fn uri_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// `YYYYMMDD'T'HHMMSS'Z'` for a Unix time.
pub fn amz_date(secs: u64) -> String {
    let (y, mo, d, h, mi, s) = leeway_core::util::civil(secs);
    format!("{y:04}{mo:02}{d:02}T{h:02}{mi:02}{s:02}Z")
}

/// The headers to add to a request: `x-amz-date`, `x-amz-security-token` when there is one, and `Authorization`.
/// `path` is the request path exactly as sent (already percent-encoded); `query` is the canonical query string;
/// `headers` are the other headers to sign, `host` included, as (lower-case name, value).
#[allow(clippy::too_many_arguments)]
pub fn sign(
    creds: &AwsCreds,
    region: &str,
    service: &str,
    method: &str,
    path: &str,
    query: &str,
    headers: &[(&str, String)],
    body: &[u8],
    now_secs: u64,
) -> Vec<(String, String)> {
    let date_time = amz_date(now_secs);
    let date = &date_time[..8];
    let mut all: Vec<(String, String)> =
        headers.iter().map(|(k, v)| (k.to_lowercase(), v.trim().to_string())).collect();
    all.push(("x-amz-date".into(), date_time.clone()));
    if let Some(t) = &creds.session_token {
        all.push(("x-amz-security-token".into(), t.clone()));
    }
    all.sort();
    let canonical_headers: String = all.iter().map(|(k, v)| format!("{k}:{v}\n")).collect();
    let signed_headers = all.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>().join(";");
    // Every service but S3 encodes each path segment a second time in the canonical request.
    let canonical_path =
        if path.is_empty() { "/".to_string() } else { path.split('/').map(uri_encode).collect::<Vec<_>>().join("/") };
    let canonical =
        format!("{method}\n{canonical_path}\n{query}\n{canonical_headers}\n{signed_headers}\n{}", sha256_hex(body));
    let scope = format!("{date}/{region}/{service}/aws4_request");
    let to_sign = format!("AWS4-HMAC-SHA256\n{date_time}\n{scope}\n{}", sha256_hex(canonical.as_bytes()));
    let k_date = hmac_sha256(format!("AWS4{}", creds.secret_key).as_bytes(), date.as_bytes());
    let k_region = hmac_sha256(&k_date, region.as_bytes());
    let k_service = hmac_sha256(&k_region, service.as_bytes());
    let k_signing = hmac_sha256(&k_service, b"aws4_request");
    let signature = hex(&hmac_sha256(&k_signing, to_sign.as_bytes()));
    let mut out = vec![("x-amz-date".to_string(), date_time)];
    if let Some(t) = &creds.session_token {
        out.push(("x-amz-security-token".into(), t.clone()));
    }
    out.push((
        "Authorization".into(),
        format!(
            "AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={signed_headers}, Signature={signature}",
            creds.access_key
        ),
    ));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn example() -> AwsCreds {
        AwsCreds {
            access_key: "AKIDEXAMPLE".into(),
            secret_key: "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY".into(),
            session_token: None,
        }
    }

    // 2015-08-30T12:36:00Z, the time of AWS's published SigV4 test suite.
    const T: u64 = 1_440_938_160;

    #[test]
    fn matches_the_aws_test_suite_get_vanilla() {
        assert_eq!(amz_date(T), "20150830T123600Z");
        let h = sign(
            &example(),
            "us-east-1",
            "service",
            "GET",
            "/",
            "",
            &[("host", "example.amazonaws.com".into())],
            b"",
            T,
        );
        assert_eq!(
            h.last().unwrap().1,
            "AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/20150830/us-east-1/service/aws4_request, SignedHeaders=host;x-amz-date, \
             Signature=5fa00fa31553b73ebf1942676e86291e8372ff2a2260956d9b8aae1d763fbf31"
        );
    }

    #[test]
    fn matches_the_aws_test_suite_post_vanilla() {
        let h = sign(
            &example(),
            "us-east-1",
            "service",
            "POST",
            "/",
            "",
            &[("host", "example.amazonaws.com".into())],
            b"",
            T,
        );
        assert!(h
            .last()
            .unwrap()
            .1
            .ends_with("Signature=5da7c1a2acd57cee7505fc6676e4e544621c30862966e37dddb68e92efbe5d6b"));
    }

    #[test]
    fn session_token_is_signed_and_sent() {
        let mut c = example();
        c.session_token = Some("TOKEN".into());
        let h =
            sign(&c, "us-east-1", "bedrock", "POST", "/model/a%3Ab/converse", "", &[("host", "h".into())], b"{}", T);
        assert_eq!(h[1], ("x-amz-security-token".into(), "TOKEN".into()));
        assert!(h[2].1.contains("SignedHeaders=host;x-amz-date;x-amz-security-token,"));
    }

    #[test]
    fn encoding() {
        assert_eq!(uri_encode("us.anthropic.claude:0"), "us.anthropic.claude%3A0");
        assert_eq!(uri_encode("a%3Ab"), "a%253Ab");
    }
}
