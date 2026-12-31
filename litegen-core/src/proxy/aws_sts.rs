//! Reaching an app's bucket through a cross-account IAM role
//! (docs/storage-access.md).
//!
//! AWS's pattern for a third party: the customer's role trusts litegen's
//! account on condition of an external ID that litegen assigns, one per app,
//! so no tenant can name another's role and have litegen assume it (the
//! "confused deputy"). litegen calls STS `AssumeRole` with its own identity,
//! signs with Signature Version 4, and caches the session it gets until five
//! minutes before it ends. Of a role that it doesn't get it remembers why for a
//! minute, for whoever only wants to sign links ([`assumed_credentials_for_links`]).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};

use crate::config::AwsConfig;
use crate::util::locked;

type HmacSha256 = Hmac<Sha256>;

/// How long an assumed session lasts: an hour, the most a role allows by default.
pub const SESSION_SECONDS: u32 = 3600;

/// A cached session is assumed again this long before it ends.
const REFRESH_MARGIN: chrono::Duration = chrono::Duration::minutes(5);

/// Temporary credentials for an assumed role.
#[derive(Debug, Clone, PartialEq)]
pub struct TempCredentials {
    pub access_key_id: String,
    pub secret_access_key: String,
    pub session_token: String,
    pub expiration: chrono::DateTime<chrono::Utc>,
}

/// STS refused, or could not be reached.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum StsError {
    #[error("{0}")]
    Refused(String),
    #[error("STS could not be reached: {0}")]
    Unreachable(String),
    #[error("litegen has no AWS identity to assume the role with: {0}")]
    NoIdentity(String),
}

/// The external ID of `app_id`'s role: `litegen-` and 32 hex characters of an
/// HMAC under the secrets key, so it is stable, needs no storage, and no
/// tenant can work out another's.
pub fn external_id(secrets_key: &[u8; 32], app_id: &str) -> String {
    let mut mac = HmacSha256::new_from_slice(secrets_key).expect("HMAC takes a key of any length");
    mac.update(b"aws-external-id:");
    mac.update(app_id.as_bytes());
    let digest = hex::encode(mac.finalize().into_bytes());
    format!("litegen-{}", &digest[..32])
}

/// Whether `arn` names an IAM role: `arn:aws[-partition]:iam::{12 digits}:role/{path and name}`.
pub fn is_role_arn(arn: &str) -> bool {
    let parts: Vec<&str> = arn.splitn(6, ':').collect();
    let [prefix, partition, service, region, account, resource] = parts.as_slice() else { return false };
    let name = resource.strip_prefix("role/").unwrap_or("");
    *prefix == "arn"
        && (*partition == "aws" || partition.starts_with("aws-"))
        && *service == "iam"
        && region.is_empty()
        && account.len() == 12
        && account.bytes().all(|b| b.is_ascii_digit())
        && !name.is_empty()
        && name.len() <= 512
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"+=,.@_-/".contains(&b))
}

/// The session name litegen gives a role it assumes for `app_id`: at most 64
/// of STS's allowed characters.
pub fn session_name(app_id: &str) -> String {
    let clean: String = format!("litegen-{app_id}").chars().map(|c| if c.is_ascii_alphanumeric() || "+=,.@-_".contains(c) { c } else { '-' }).collect();
    clean.chars().take(64).collect()
}

fn hmac(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut mac = HmacSha256::new_from_slice(key).expect("HMAC takes a key of any length");
    mac.update(data);
    mac.finalize().into_bytes().to_vec()
}

fn sha256_hex(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}

/// SigV4's canonical request. `headers` are lowercase names and their
/// values; they are sorted here.
fn canonical_request(method: &str, path: &str, query: &str, headers: &[(String, String)], payload_hash: &str) -> String {
    let mut headers = headers.to_vec();
    headers.sort();
    let canonical: String = headers.iter().map(|(k, v)| format!("{k}:{}\n", v.trim())).collect();
    let signed: Vec<&str> = headers.iter().map(|(k, _)| k.as_str()).collect();
    format!("{method}\n{path}\n{query}\n{canonical}\n{}\n{payload_hash}", signed.join(";"))
}

/// The `Authorization` header for a canonical request signed at `amz_date`
/// (`YYYYMMDDTHHMMSSZ`).
fn authorization(access_key: &str, secret: &str, amz_date: &str, region: &str, service: &str, headers: &[(String, String)], canonical: &str) -> String {
    let date = &amz_date[..8];
    let scope = format!("{date}/{region}/{service}/aws4_request");
    let string_to_sign = format!("AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{}", sha256_hex(canonical.as_bytes()));
    let k_date = hmac(format!("AWS4{secret}").as_bytes(), date.as_bytes());
    let k_region = hmac(&k_date, region.as_bytes());
    let k_service = hmac(&k_region, service.as_bytes());
    let k_signing = hmac(&k_service, b"aws4_request");
    let signature = hex::encode(hmac(&k_signing, string_to_sign.as_bytes()));
    let mut names: Vec<&str> = headers.iter().map(|(k, _)| k.as_str()).collect();
    names.sort_unstable();
    format!("AWS4-HMAC-SHA256 Credential={access_key}/{scope}, SignedHeaders={}, Signature={signature}", names.join(";"))
}

/// RFC 3986 percent-encoding, as SigV4 wants it: every byte but the unreserved.
fn uri_encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// Why litegen found no key of its own.
#[derive(Debug, Default)]
pub(crate) struct NoKey {
    /// Why each role that was set up to give one didn't.
    pub(crate) why: String,
    /// Whether that may pass: one of them couldn't be asked, or had no time.
    may_pass: bool,
}

/// [`found_key`], for a start that ends without one. A container is often up before its network is, or before what has its role's key, so a
/// role that can't be asked is asked again for about 8 s. One that says no isn't, but for an EC2 instance's: the library doesn't tell that it has
/// no role from an answer that can't be read.
pub(crate) fn found_key_at_start() -> Result<s3::creds::Credentials, String> {
    let began = Instant::now();
    for wait in crate::supervise::BOOT_RETRY_WAITS {
        match found_key() {
            // Whoever took that long to fail has had its time.
            Err(none) if none.may_pass && began.elapsed() < Duration::from_secs(8) => {
                tracing::warn!("litegen has no key for its bucket yet, and asks again in {} ms: {}", wait.as_millis(), none.why);
                std::thread::sleep(wait);
            }
            found => return found.map_err(|none| none.why),
        }
    }
    found_key().map_err(|none| none.why)
}

/// A key of litegen's own, from the first place that has one where AWS's own tools look: `AWS_ACCESS_KEY_ID` and
/// `AWS_SECRET_ACCESS_KEY`, the default profile of `~/.aws/credentials`, a web identity, the role of the container, that of the
/// instance. A blank one is none; `Credentials::new`, which goes the same way, would sign with it.
///
/// A role is asked over the network, which blocks.
fn found_key() -> Result<s3::creds::Credentials, NoKey> {
    use s3::creds::{error::CredentialsError, Credentials};
    let blank = |text: &Option<String>| text.as_deref().is_none_or(|text| text.trim().is_empty());
    let whole = |mut key: Credentials| {
        for token in [&mut key.session_token, &mut key.security_token] {
            if blank(token) {
                *token = None;
            }
        }
        (!blank(&key.access_key) && !blank(&key.secret_key)).then_some(key)
    };
    let at_hand = Credentials::from_env().ok().and_then(whole).or_else(|| Credentials::from_profile(None).ok().and_then(whole));
    if let Some(key) = at_hand {
        return Ok(key);
    }

    // AWS's token service answers over HTTPS, maybe before litegen has opened any other connection.
    crate::shared::ensure_crypto_provider();
    type Ask = fn() -> Result<Credentials, CredentialsError>;
    let roles: [([&str; 2], Ask); 2] = [
        (["AWS_ROLE_ARN", "AWS_WEB_IDENTITY_TOKEN_FILE"], || Credentials::from_sts_env("aws-creds")),
        (["AWS_CONTAINER_CREDENTIALS_RELATIVE_URI", "AWS_CONTAINER_CREDENTIALS_FULL_URI"], Credentials::from_container_credentials_provider),
    ];
    let (mut why, mut may_pass) = (Vec::new(), false);
    let passes = |e: &CredentialsError| match e {
        CredentialsError::Atto(_) | CredentialsError::ContainerCredentialsRequest => true,
        CredentialsError::UnexpectedStatusCode(status) => *status == 429 || *status >= 500,
        _ => false,
    };
    for (settings, ask) in roles {
        let Some(setting) = settings.into_iter().find(|name| !blank(&std::env::var(name).ok())) else { continue };
        let none = match ask() {
            Ok(key) => return Ok(key),
            Err(CredentialsError::Env(_)) => "it takes both AWS_ROLE_ARN and AWS_WEB_IDENTITY_TOKEN_FILE".to_string(),
            // The token service answered, but with no key: the library looks for one in its refusal too.
            Err(CredentialsError::SerdeXml(_)) => "AWS's token service refused, so look at the role's trust policy".to_string(),
            Err(e) => {
                may_pass |= passes(&e);
                e.to_string()
            }
        };
        why.push(format!("{setting} gave none: {none}"));
    }
    match Credentials::from_instance_metadata_v2(false).or_else(|_| Credentials::from_instance_metadata(false)) {
        Ok(key) => return Ok(key),
        Err(CredentialsError::NotEc2) => {}
        Err(e) => {
            may_pass |= passes(&e);
            why.push(format!("this instance gave none, and may have no role: {e}"));
        }
    }
    Err(NoKey { why: why.join("; "), may_pass })
}

/// litegen's own credentials: the `aws` config's, else the standard chain.
async fn identity(cfg: &AwsConfig) -> Result<(String, String, Option<String>), StsError> {
    if let (Some(key), Some(secret)) = (cfg.access_key_id.as_deref(), cfg.secret_access_key.as_deref()) {
        return Ok((key.to_string(), secret.to_string(), cfg.session_token.clone()));
    }
    let found = tokio::task::spawn_blocking(found_key).await.map_err(|e| StsError::NoIdentity(e.to_string()))?;
    // A customer may read the error. Which role gave no key, and why, is for whoever runs litegen.
    let nothing = || StsError::NoIdentity("the AWS credential chain found nothing".into());
    let creds = found.map_err(|none| {
        if !none.why.is_empty() {
            tracing::warn!("litegen has no AWS key of its own to take a customer's role with: {}", none.why);
        }
        nothing()
    })?;
    match (creds.access_key, creds.secret_key) {
        (Some(key), Some(secret)) => Ok((key, secret, creds.session_token.or(creds.security_token))),
        _ => Err(nothing()),
    }
}

/// The text of the first `<tag>` in `xml`, its five XML entities undone.
fn xml_text(xml: &str, tag: &str) -> Option<String> {
    let start = xml.find(&format!("<{tag}>"))? + tag.len() + 2;
    let end = start + xml[start..].find(&format!("</{tag}>"))?;
    Some(xml[start..end].replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&"))
}

/// POST one STS action, signed as litegen. Answers the response body.
async fn call_sts(cfg: &AwsConfig, params: &[(&str, &str)]) -> Result<String, StsError> {
    let region = cfg.region.clone().unwrap_or_else(|| "us-east-1".into());
    let endpoint = cfg.sts_endpoint.clone().unwrap_or_else(|| format!("https://sts.{region}.amazonaws.com"));
    let url = reqwest::Url::parse(&endpoint).map_err(|e| StsError::Unreachable(format!("bad STS endpoint {endpoint}: {e}")))?;
    let host = match url.port() {
        Some(port) => format!("{}:{port}", url.host_str().unwrap_or("")),
        None => url.host_str().unwrap_or("").to_string(),
    };
    let (key, secret, token) = identity(cfg).await?;
    let mut sorted = params.to_vec();
    sorted.sort();
    let body: String = sorted.iter().map(|(k, v)| format!("{k}={}", uri_encode(v))).collect::<Vec<_>>().join("&");
    let amz_date = chrono::Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
    let mut headers = vec![
        ("content-type".to_string(), "application/x-www-form-urlencoded; charset=utf-8".to_string()),
        ("host".to_string(), host),
        ("x-amz-date".to_string(), amz_date.clone()),
    ];
    if let Some(t) = token.as_deref() {
        headers.push(("x-amz-security-token".to_string(), t.to_string()));
    }
    let path = if url.path().is_empty() { "/" } else { url.path() };
    let canonical = canonical_request("POST", path, "", &headers, &sha256_hex(body.as_bytes()));
    let auth = authorization(&key, &secret, &amz_date, &region, "sts", &headers, &canonical);
    let client = crate::providers::api_client(Duration::from_secs(15), &HashMap::new());
    let mut req = client.post(url).header("authorization", auth).body(body);
    for (k, v) in headers.iter().filter(|(k, _)| k != "host") {
        req = req.header(k.as_str(), v.as_str());
    }
    let resp = req.send().await.map_err(|e| StsError::Unreachable(e.without_url().to_string()))?;
    let status = resp.status();
    let text = resp.text().await.map_err(|e| StsError::Unreachable(e.to_string()))?;
    if !status.is_success() {
        let message = xml_text(&text, "Message").unwrap_or_else(|| format!("STS answered HTTP {status}"));
        let code = xml_text(&text, "Code").unwrap_or_default();
        return Err(StsError::Refused(if code.is_empty() { message } else { format!("{code}: {message}") }));
    }
    Ok(text)
}

/// What is known of a role: the session litegen has of it, and why it got none
/// when it last asked.
#[derive(Default)]
struct Role {
    session: Option<TempCredentials>,
    failed: Option<(Instant, StsError)>,
}

impl Role {
    /// The session, while it has more than [`REFRESH_MARGIN`] left.
    fn current(&self) -> Option<&TempCredentials> {
        self.session.as_ref().filter(|c| c.expiration - chrono::Utc::now() > REFRESH_MARGIN)
    }

    /// Why there is none, when that was found out less than `ago` ago.
    fn failed_since(&self, ago: Duration) -> Option<&StsError> {
        self.failed.as_ref().filter(|(at, _)| at.elapsed() < ago).map(|(_, why)| why)
    }
}

/// Roles by (STS endpoint, role ARN, external id). Whoever asks AWS about one
/// holds its lock meanwhile, so everybody else who wants it waits for that
/// answer.
type Roles = Mutex<HashMap<(String, String, String), Arc<tokio::sync::Mutex<Role>>>>;

fn role(cfg: &AwsConfig, role_arn: &str, external_id: &str) -> Arc<tokio::sync::Mutex<Role>> {
    static ROLES: std::sync::OnceLock<Roles> = std::sync::OnceLock::new();
    let key = (cfg.sts_endpoint.clone().unwrap_or_default(), role_arn.to_string(), external_id.to_string());
    let mut roles = locked(ROLES.get_or_init(Roles::default));
    if !roles.contains_key(&key) {
        // A tenant may name any role, and another every time.
        roles.retain(|_, role| {
            Arc::strong_count(role) > 1 || role.try_lock().map_or(true, |role| role.current().is_some() || role.failed_since(FAILED_LOOKUP_TTL).is_some())
        });
    }
    roles.entry(key).or_default().clone()
}

/// A session of `role_arn` under `external_id`: the cached one while it has
/// more than five minutes left, else a new `AssumeRole`.
pub async fn assumed_credentials(cfg: &AwsConfig, role_arn: &str, external_id: &str, session: &str) -> Result<TempCredentials, StsError> {
    session_of(cfg, role_arn, external_id, session, Duration::ZERO).await
}

/// [`assumed_credentials`] for signing links, which litegen can sign itself: a
/// role that AWS refused in the last minute, or couldn't be asked about, isn't
/// asked for again. Whoever has a file to read or to keep asks at once.
pub async fn assumed_credentials_for_links(cfg: &AwsConfig, role_arn: &str, external_id: &str, session: &str) -> Result<TempCredentials, StsError> {
    session_of(cfg, role_arn, external_id, session, FAILED_LOOKUP_TTL).await
}

/// `remembered` is how old a failure may be to stand for a new answer.
async fn session_of(cfg: &AwsConfig, role_arn: &str, external_id: &str, session: &str, remembered: Duration) -> Result<TempCredentials, StsError> {
    let began = Instant::now();
    let known = role(cfg, role_arn, external_id);
    let mut role = known.lock().await;
    if let Some(session) = role.current() {
        return Ok(session.clone());
    }
    // What came while this waited for the lock is its answer too.
    if let Some(why) = role.failed_since(remembered + began.elapsed()) {
        return Err(why.clone());
    }
    let assumed = assume(cfg, role_arn, external_id, session).await;
    *role = match &assumed {
        Ok(session) => Role { session: Some(session.clone()), failed: None },
        Err(why) => Role { session: None, failed: Some((Instant::now(), why.clone())) },
    };
    assumed
}

/// Ask STS for a new session of `role_arn`.
async fn assume(cfg: &AwsConfig, role_arn: &str, external_id: &str, session: &str) -> Result<TempCredentials, StsError> {
    let duration = SESSION_SECONDS.to_string();
    let body = call_sts(
        cfg,
        &[
            ("Action", "AssumeRole"),
            ("DurationSeconds", &duration),
            ("ExternalId", external_id),
            ("RoleArn", role_arn),
            ("RoleSessionName", session),
            ("Version", "2011-06-15"),
        ],
    )
    .await?;
    let field = |tag: &str| xml_text(&body, tag).ok_or_else(|| StsError::Refused(format!("STS's answer has no {tag}")));
    Ok(TempCredentials {
        access_key_id: field("AccessKeyId")?,
        secret_access_key: field("SecretAccessKey")?,
        session_token: field("SessionToken")?,
        expiration: chrono::DateTime::parse_from_rfc3339(&field("Expiration")?)
            .map_err(|e| StsError::Refused(format!("STS's Expiration does not parse: {e}")))?
            .with_timezone(&chrono::Utc),
    })
}

/// How long a failure is remembered: with STS unreachable, each storage read
/// would otherwise wait out its timeout again, and each page of rows.
const FAILED_LOOKUP_TTL: Duration = Duration::from_secs(60);

/// litegen's own principal, which a role's trust policy names: STS
/// `GetCallerIdentity`, cached once found, and a failure for a minute.
pub async fn caller_arn(cfg: &AwsConfig) -> Result<String, StsError> {
    static FOUND: std::sync::OnceLock<Mutex<HashMap<String, String>>> = std::sync::OnceLock::new();
    static FAILED: std::sync::OnceLock<Mutex<HashMap<String, (Instant, StsError)>>> = std::sync::OnceLock::new();
    let found = FOUND.get_or_init(|| Mutex::new(HashMap::new()));
    let failed = FAILED.get_or_init(|| Mutex::new(HashMap::new()));
    let key = format!("{}|{}", cfg.sts_endpoint.clone().unwrap_or_default(), cfg.access_key_id.clone().unwrap_or_default());
    if let Some(arn) = locked(found).get(&key) {
        return Ok(arn.clone());
    }
    if let Some((at, e)) = locked(failed).get(&key) {
        if at.elapsed() < FAILED_LOOKUP_TTL {
            return Err(e.clone());
        }
    }
    let lookup = async {
        let body = call_sts(cfg, &[("Action", "GetCallerIdentity"), ("Version", "2011-06-15")]).await?;
        xml_text(&body, "Arn").ok_or_else(|| StsError::Refused("STS's answer has no Arn".into()))
    };
    match lookup.await {
        Ok(arn) => {
            locked(failed).remove(&key);
            locked(found).insert(key, arn.clone());
            Ok(arn)
        }
        Err(e) => {
            locked(failed).insert(key, (Instant::now(), e.clone()));
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sigv4_matches_the_aws_example() {
        // AWS's own worked example (IAM ListUsers, AKIDEXAMPLE, 2015-08-30).
        let headers = vec![
            ("content-type".to_string(), "application/x-www-form-urlencoded; charset=utf-8".to_string()),
            ("host".to_string(), "iam.amazonaws.com".to_string()),
            ("x-amz-date".to_string(), "20150830T123600Z".to_string()),
        ];
        let canonical = canonical_request("GET", "/", "Action=ListUsers&Version=2010-05-08", &headers, &sha256_hex(b""));
        assert_eq!(sha256_hex(canonical.as_bytes()), "f536975d06c0309214f805bb90ccff089219ecd68b2577efef23edd43b7e1a59");
        let auth = authorization("AKIDEXAMPLE", "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY", "20150830T123600Z", "us-east-1", "iam", &headers, &canonical);
        assert_eq!(
            auth,
            "AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/20150830/us-east-1/iam/aws4_request, \
             SignedHeaders=content-type;host;x-amz-date, \
             Signature=5d672d79c15b13162d9279b0855cfba6789a8edb4c82c400e06b5924a6f2b5d7"
        );
    }

    #[test]
    fn the_external_id_is_stable_per_app_and_differs_between_apps() {
        let key = [7u8; 32];
        let a = external_id(&key, "app-a");
        assert_eq!(a, external_id(&key, "app-a"));
        assert_ne!(a, external_id(&key, "app-b"));
        assert_ne!(a, external_id(&[8u8; 32], "app-a"), "another gateway's secrets key");
        assert!(a.starts_with("litegen-") && a.len() == 40 && a[8..].bytes().all(|b| b.is_ascii_hexdigit()), "{a}");
    }

    #[test]
    fn only_iam_role_arns_are_taken() {
        for good in
            ["arn:aws:iam::123456789012:role/litegen-writer", "arn:aws-cn:iam::123456789012:role/path/to/r", "arn:aws-us-gov:iam::123456789012:role/r+=,.@_-"]
        {
            assert!(is_role_arn(good), "{good}");
        }
        for bad in [
            "arn:aws:s3:::bucket",
            "arn:aws:iam::12345:role/x",
            "arn:aws:iam::123456789012:user/x",
            "arn:aws:iam:us-east-1:123456789012:role/x",
            "arn:aws:iam::123456789012:role/",
            "role/x",
            "",
        ] {
            assert!(!is_role_arn(bad), "{bad}");
        }
    }

    #[test]
    fn session_names_fit_sts() {
        assert_eq!(session_name("app 1/x"), "litegen-app-1-x");
        assert_eq!(session_name(&"a".repeat(100)).len(), 64);
    }

    #[test]
    fn xml_text_reads_a_tag_and_unescapes_it() {
        let xml = "<E><Code>AccessDenied</Code><Message>no &amp; never &lt;here&gt;</Message></E>";
        assert_eq!(xml_text(xml, "Code").as_deref(), Some("AccessDenied"));
        assert_eq!(xml_text(xml, "Message").as_deref(), Some("no & never <here>"));
        assert_eq!(xml_text(xml, "Missing"), None);
    }

    #[test]
    fn uri_encoding_keeps_only_the_unreserved() {
        assert_eq!(uri_encode("arn:aws:iam::1:role/a b~_.-"), "arn%3Aaws%3Aiam%3A%3A1%3Arole%2Fa%20b~_.-");
    }

    #[tokio::test]
    async fn a_failed_identity_lookup_is_remembered_for_a_minute() {
        use wiremock::{matchers::method, Mock, MockServer, ResponseTemplate};
        let sts = MockServer::start().await;
        Mock::given(method("POST")).respond_with(ResponseTemplate::new(503)).mount(&sts).await;
        let cfg = AwsConfig {
            access_key_id: Some("AKIA-failed-lookup-test".into()),
            secret_access_key: Some("secret".into()),
            sts_endpoint: Some(sts.uri()),
            ..Default::default()
        };
        let first = caller_arn(&cfg).await.unwrap_err();
        let again = caller_arn(&cfg).await.unwrap_err();
        assert_eq!(first, again);
        assert_eq!(sts.received_requests().await.unwrap().len(), 1, "the second read answered from the failure it remembered");
    }

    /// Whoever wants a role that AWS is being asked for has that answer, a refusal
    /// too: a hundred files kept at once ask once. One who comes later, and has a
    /// file to keep, asks again; one who only signs links doesn't, for a minute.
    #[tokio::test]
    async fn those_who_want_a_role_at_the_same_time_share_one_answer() {
        use wiremock::{matchers::method, Mock, MockServer, ResponseTemplate};
        for (status, name) in [(200, "shared"), (403, "refused")] {
            let sts = MockServer::start().await;
            let session = format!(
                "<R><AccessKeyId>ASIA1</AccessKeyId><SecretAccessKey>s</SecretAccessKey><SessionToken>t</SessionToken><Expiration>{}</Expiration></R>",
                (chrono::Utc::now() + chrono::Duration::hours(12)).to_rfc3339()
            );
            Mock::given(method("POST"))
                .respond_with(ResponseTemplate::new(status).set_body_string(session).set_delay(Duration::from_millis(300)))
                .mount(&sts)
                .await;
            let cfg =
                AwsConfig { access_key_id: Some("AKIA".into()), secret_access_key: Some("secret".into()), sts_endpoint: Some(sts.uri()), ..Default::default() };
            let role = format!("arn:aws:iam::123456789012:role/{name}");
            let answers = futures::future::join_all((0..5).map(|_| assumed_credentials(&cfg, &role, "litegen-x", "litegen-test"))).await;
            assert!(answers.iter().all(|answer| answer.is_ok() == (status == 200)), "{answers:?}");
            let asked = async || sts.received_requests().await.unwrap().len();
            assert_eq!(asked().await, 1, "{name}");
            assert_eq!(assumed_credentials_for_links(&cfg, &role, "litegen-x", "litegen-test").await.is_ok(), status == 200);
            assert_eq!(asked().await, 1, "{name}: remembered");
            assert_eq!(assumed_credentials(&cfg, &role, "litegen-x", "litegen-test").await.is_ok(), status == 200);
            assert_eq!(asked().await, if status == 200 { 1 } else { 2 }, "{name}: a session is kept, a refusal asked about again");
        }
    }
}
