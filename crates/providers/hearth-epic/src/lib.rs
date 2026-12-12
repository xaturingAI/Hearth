//! Epic Games Store for Hearth.
//!
//! Sign-in has two ways in, both ending in a session of Epic's launcher
//! client (the one the Epic Games Launcher and Legendary use):
//!
//! - **Browser, no copying** ([`Client::start_device_login`]): Epic's device
//!   authorization. The user opens `epicgames.com/activate?userCode=…`,
//!   signs in and confirms; Hearth polls the token endpoint and notices on
//!   its own. Only some Epic clients may start this flow; the launcher
//!   client gets `unsupported_grant_type` (checked live 2026-12-12), so the
//!   first step uses the Fortnite Switch client (as many community tools
//!   do) and the session is then swapped for a launcher session with an
//!   exchange code. The user chose this on 2026-12-12.
//! - **Code** ([`Client::sign_in_with_code`]): the Legendary way. The user
//!   signs in at [`code_login_url`] and pastes the `authorizationCode`.
//!
//! Facts come from Legendary (`legendary/api/egs.py`, `core.py`, GPL-3.0,
//! read for facts only), EpicResearch
//! (`docs/account/endpoints/get_device_authorization.md`,
//! `docs/auth/grant_types/device_code.md`, `exchange_code.md`) and live
//! answers from Epic's servers.

pub mod library;
pub mod install;
pub mod manifest;

use hearth_core::redact::Redacted;
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// Account service (Legendary `_oauth_host`).
pub const OAUTH: &str = "https://account-public-service-prod03.ol.epicgames.com/account/api/oauth";

/// An OAuth client of Epic's.
#[derive(Debug, Clone, Copy)]
pub struct ClientCreds {
    pub id: &'static str,
    pub secret: &'static str,
}

/// `launcherAppClient2`: Legendary `_user_basic` / `_pw_basic`.
pub const LAUNCHER: ClientCreds = ClientCreds { id: "34a02cf8f4414e29b15921876da36f9a", secret: "daafbccc737745039dffe53d94fc76cf" };

/// `fortniteNewSwitchGameClient` (EpicResearch `docs/auth/auth_clients.md`):
/// may start device authorization. Used only for that first step.
pub const SWITCH: ClientCreds = ClientCreds { id: "98f7e42c2e3a4f86a74eb43fbb41ed39", secret: "0a2449a2-001a-451e-afec-3e812901c4d7" };

/// Error code while the user has not confirmed yet (seen live).
const PENDING: &str = "errors.com.epicgames.account.oauth.authorization_pending";

/// Where the code way sends the user (Legendary `get_auth_url`): Epic's
/// login, then a page with JSON holding `authorizationCode`.
pub fn code_login_url() -> String {
    let redirect = format!("https://www.epicgames.com/id/api/redirect?clientId={}&responseType=code", LAUNCHER.id);
    let mut u = url::Url::parse("https://www.epicgames.com/id/login").expect("static url");
    u.query_pairs_mut().append_pair("redirectUrl", &redirect);
    u.into()
}

#[derive(Debug, thiserror::Error)]
pub enum EpicError {
    #[error("could not reach Epic: {0}")]
    Http(#[from] reqwest::Error),
    /// Epic answered with an error code.
    #[error("{message}")]
    Api { code: String, message: String, status: u16 },
    #[error("the sign-in code ran out after 10 minutes; start again")]
    Expired,
    #[error("Epic's answer was not understood: {0}")]
    Parse(String),
    #[error("{0}")]
    Input(String),
}

impl EpicError {
    /// The saved sign-in is no longer accepted (sign in again).
    pub fn is_signed_out(&self) -> bool {
        match self {
            EpicError::Api { code, status, .. } => {
                code.ends_with("invalid_grant")
                    || code.contains("refresh_token")
                    || code.ends_with("token_verification_failed")
                    || code.ends_with("invalid_token")
                    || *status == 401
            }
            _ => false,
        }
    }
}

pub type Result<T> = std::result::Result<T, EpicError>;

/// A signed-in session (token endpoint answer).
#[derive(Clone, Serialize, Deserialize)]
pub struct Session {
    pub access_token: Redacted<String>,
    /// Seconds the access token lives.
    #[serde(default)]
    pub expires_in: u64,
    pub refresh_token: Option<Redacted<String>>,
    #[serde(default)]
    pub refresh_expires: u64,
    pub account_id: String,
    #[serde(rename = "displayName", default)]
    pub display_name: String,
    #[serde(default)]
    pub client_id: String,
    /// Unix seconds when this was received (set by Hearth).
    #[serde(default)]
    pub received_at: i64,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Session")
            .field("account_id", &self.account_id)
            .field("display_name", &self.display_name)
            .field("client_id", &self.client_id)
            .field("expires_in", &self.expires_in)
            .finish_non_exhaustive()
    }
}

impl Session {
    /// The access token is good for at least `margin` more seconds.
    pub fn fresh(&self, now: i64, margin: i64) -> bool {
        self.received_at + self.expires_in as i64 > now + margin
    }
}

/// A device sign-in waiting for the user (`deviceAuthorization` answer).
#[derive(Debug, Clone, Deserialize)]
pub struct DeviceLogin {
    pub user_code: String,
    pub device_code: Redacted<String>,
    pub verification_uri_complete: String,
    #[serde(default = "ten_minutes")]
    pub expires_in: u64,
    #[serde(default = "ten_seconds")]
    pub interval: u64,
}

fn ten_minutes() -> u64 {
    600
}
fn ten_seconds() -> u64 {
    10
}

/// One look at a device sign-in.
#[derive(Debug)]
pub enum Poll {
    /// Not confirmed yet.
    Waiting,
    /// Confirmed: a launcher session.
    Done(Box<Session>),
}

#[derive(Deserialize)]
struct ApiError {
    #[serde(rename = "errorCode", default)]
    error_code: String,
    #[serde(rename = "errorMessage", default)]
    error_message: String,
}

pub fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// Turns an Epic answer into `T`, or its error code into [`EpicError::Api`].
fn decode<T: serde::de::DeserializeOwned>(status: u16, body: &[u8]) -> Result<T> {
    if status >= 400 {
        let e: ApiError = serde_json::from_slice(body).unwrap_or(ApiError { error_code: String::new(), error_message: String::new() });
        let message = if e.error_message.is_empty() { format!("Epic answered HTTP {status}") } else { e.error_message };
        return Err(EpicError::Api { code: e.error_code, message, status });
    }
    serde_json::from_slice(body).map_err(|e| EpicError::Parse(e.to_string()))
}

/// Pulls the authorization code out of what the user pasted: the whole
/// JSON page, the `"authorizationCode":"…"` part, or the bare code.
pub fn parse_auth_code(input: &str) -> Result<String> {
    let s = input.trim();
    if let Some(i) = s.find("authorizationCode") {
        let rest = &s[i + "authorizationCode".len()..];
        let rest = rest.trim_start_matches(|c: char| c == '"' || c == ':' || c.is_whitespace());
        if rest.starts_with("null") {
            return Err(EpicError::Input("that page has no code: sign in on Epic's page first, then copy it again".into()));
        }
        let code: String = rest.chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
        if code.len() >= 16 {
            return Ok(code);
        }
    } else if s.len() >= 16 && s.len() <= 64 && s.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Ok(s.to_owned());
    }
    Err(EpicError::Input("no Epic code found: copy the whole page Epic shows after you sign in".into()))
}

#[derive(Clone)]
pub struct Client {
    http: reqwest::Client,
}

impl Client {
    pub fn new(version: &str) -> Result<Self> {
        let http = reqwest::Client::builder()
            .user_agent(format!("Hearth/{version} (FreeBSD; +game launcher)"))
            .timeout(Duration::from_secs(30))
            .build()?;
        Ok(Client { http })
    }

    pub(crate) fn http(&self) -> &reqwest::Client {
        &self.http
    }

    async fn token(&self, creds: ClientCreds, form: &[(&str, &str)]) -> Result<Session> {
        let mut form = form.to_vec();
        form.push(("token_type", "eg1"));
        let r = self.http.post(format!("{OAUTH}/token")).basic_auth(creds.id, Some(creds.secret)).form(&form).send().await?;
        let status = r.status().as_u16();
        let body = r.bytes().await?;
        let mut s: Session = decode(status, &body)?;
        s.received_at = now();
        Ok(s)
    }

    /// Step 1 of the browser way: a code for `epicgames.com/activate`.
    pub async fn start_device_login(&self) -> Result<DeviceLogin> {
        // An app token of the Switch client (client_credentials has no
        // account_id, so it is read loosely).
        let r = self
            .http
            .post(format!("{OAUTH}/token"))
            .basic_auth(SWITCH.id, Some(SWITCH.secret))
            .form(&[("grant_type", "client_credentials"), ("token_type", "eg1")])
            .send()
            .await?;
        let status = r.status().as_u16();
        let body = r.bytes().await?;
        #[derive(Deserialize)]
        struct AppToken {
            access_token: Redacted<String>,
        }
        let app: AppToken = decode(status, &body)?;
        let r = self
            .http
            .post(format!("{OAUTH}/deviceAuthorization"))
            .bearer_auth(app.access_token.expose())
            .form(&[("prompt", "login")])
            .send()
            .await?;
        let status = r.status().as_u16();
        let body = r.bytes().await?;
        decode(status, &body)
    }

    /// Step 2: has the user confirmed? On success the Switch session is
    /// swapped for a launcher session and then ended.
    pub async fn poll_device_login(&self, login: &DeviceLogin) -> Result<Poll> {
        match self.token(SWITCH, &[("grant_type", "device_code"), ("device_code", login.device_code.expose())]).await {
            Ok(switch) => {
                let launcher = self.swap(&switch, LAUNCHER).await;
                self.end_session(&switch).await;
                Ok(Poll::Done(Box::new(launcher?)))
            }
            Err(EpicError::Api { code, .. }) if code == PENDING || code.ends_with("slow_down") => Ok(Poll::Waiting),
            Err(EpicError::Api { code, .. }) if code.ends_with("invalid_grant") || code.contains("not_found") || code.contains("expired") => {
                Err(EpicError::Expired)
            }
            Err(e) => Err(e),
        }
    }

    /// Polls every `interval` seconds until the user confirms, the code runs
    /// out, or `cancelled` says stop.
    pub async fn wait_for_device_login(&self, login: &DeviceLogin, cancelled: impl Fn() -> bool) -> Result<Session> {
        let until = tokio::time::Instant::now() + Duration::from_secs(login.expires_in);
        let step = Duration::from_secs(login.interval.clamp(2, 30));
        loop {
            tokio::time::sleep(step).await;
            if cancelled() {
                return Err(EpicError::Input("sign-in cancelled".into()));
            }
            if tokio::time::Instant::now() >= until {
                return Err(EpicError::Expired);
            }
            if let Poll::Done(s) = self.poll_device_login(login).await? {
                return Ok(*s);
            }
        }
    }

    /// The code way: `authorizationCode` from the login page.
    pub async fn sign_in_with_code(&self, code: &str) -> Result<Session> {
        self.token(LAUNCHER, &[("grant_type", "authorization_code"), ("code", code)]).await
    }

    /// A new session from a saved refresh token (it is replaced: save the
    /// new one).
    pub async fn refresh(&self, refresh_token: &str) -> Result<Session> {
        self.token(LAUNCHER, &[("grant_type", "refresh_token"), ("refresh_token", refresh_token)]).await
    }

    /// Asks Epic whether the session is valid (Legendary `resume_session`):
    /// the sign-in check Hearth shows after signing in.
    pub async fn verify(&self, s: &Session) -> Result<String> {
        let r = self.http.get(format!("{OAUTH}/verify")).bearer_auth(s.access_token.expose()).send().await?;
        let status = r.status().as_u16();
        let body = r.bytes().await?;
        #[derive(Deserialize)]
        struct V {
            account_id: String,
        }
        let v: V = decode(status, &body)?;
        if v.account_id != s.account_id {
            return Err(EpicError::Parse("Epic verified a different account".into()));
        }
        Ok(v.account_id)
    }

    /// A one-time exchange code (Legendary `get_game_token`); games get it
    /// as `-AUTH_PASSWORD`, and it moves a session to another client.
    pub async fn exchange_code(&self, s: &Session) -> Result<Redacted<String>> {
        let r = self.http.get(format!("{OAUTH}/exchange")).bearer_auth(s.access_token.expose()).send().await?;
        let status = r.status().as_u16();
        let body = r.bytes().await?;
        #[derive(Deserialize)]
        struct E {
            code: Redacted<String>,
        }
        Ok(decode::<E>(status, &body)?.code)
    }

    /// The ownership token file some games want at launch (Legendary
    /// `get_ownership_token`: form `nsCatalogItemId={ns}:{catalog id}`,
    /// raw bytes back).
    pub async fn ownership_token(&self, s: &Session, namespace: &str, catalog_item_id: &str) -> Result<Vec<u8>> {
        let url = format!(
            "https://ecommerceintegration-public-service-ecomprod02.ol.epicgames.com/ecommerceintegration/api/public/platforms/EPIC/identities/{}/ownershipToken",
            s.account_id
        );
        let r = self.http.post(url).bearer_auth(s.access_token.expose()).form(&[("nsCatalogItemId", format!("{namespace}:{catalog_item_id}"))]).send().await?;
        let status = r.status().as_u16();
        let body = r.bytes().await?;
        if status >= 400 {
            return Err(decode::<serde_json::Value>(status, &body).err().unwrap_or(EpicError::Parse(format!("HTTP {status}"))));
        }
        Ok(body.to_vec())
    }

    async fn swap(&self, from: &Session, to: ClientCreds) -> Result<Session> {
        let code = self.exchange_code(from).await?;
        self.token(to, &[("grant_type", "exchange_code"), ("exchange_code", code.expose())]).await
    }

    /// Ends a session on Epic's side (Legendary `invalidate_session`).
    /// Best effort: sign-out goes on locally either way.
    pub async fn end_session(&self, s: &Session) {
        let url = format!("{OAUTH}/sessions/kill/{}", s.access_token.expose());
        if let Err(e) = self.http.delete(url).bearer_auth(s.access_token.expose()).send().await {
            tracing::debug!("ending Epic session: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_code_in_what_was_pasted() {
        let page = r#"{"warning":"Do not share this code with any 3rd party service. It allows full access to your Epic account.","redirectUrl":"https://localhost/launcher/authorized?code=0123456789abcdef0123456789abcdef","authorizationCode":"0123456789abcdef0123456789abcdef","exchangeCode":null,"sid":null}"#;
        assert_eq!(parse_auth_code(page).unwrap(), "0123456789abcdef0123456789abcdef");
        assert_eq!(parse_auth_code("  0123456789abcdef0123456789abcdef \n").unwrap(), "0123456789abcdef0123456789abcdef");
        assert_eq!(parse_auth_code(r#""authorizationCode": "abcdefabcdefabcdefabcdef""#).unwrap(), "abcdefabcdefabcdefabcdef");
        let not_signed_in = r#"{"redirectUrl":"https://x","authorizationCode":null,"sid":null}"#;
        assert!(parse_auth_code(not_signed_in).unwrap_err().to_string().contains("sign in on Epic's page first"));
        assert!(parse_auth_code("hello").is_err());
        assert!(parse_auth_code("").is_err());
    }

    #[test]
    fn login_url_carries_the_launcher_redirect() {
        let u = code_login_url();
        assert!(u.starts_with("https://www.epicgames.com/id/login?redirectUrl=https%3A%2F%2Fwww.epicgames.com%2Fid%2Fapi%2Fredirect%3FclientId%3D34a02cf8f4414e29b15921876da36f9a"));
        assert!(u.ends_with("responseType%3Dcode"));
    }

    #[test]
    fn errors_are_read_from_epic_answers() {
        let pending = br#"{"errorCode":"errors.com.epicgames.account.oauth.authorization_pending","errorMessage":"The authorization server request is still pending as the end user has yet to visit and enter the verification code.","messageVars":[],"numericErrorCode":18115}"#;
        match decode::<Session>(400, pending) {
            Err(EpicError::Api { code, status, .. }) => {
                assert_eq!(code, PENDING);
                assert_eq!(status, 400);
            }
            other => panic!("{other:?}"),
        }
        let gone = br#"{"errorCode":"errors.com.epicgames.common.oauth.invalid_grant","errorMessage":"invalid_grant"}"#;
        assert!(decode::<Session>(400, gone).unwrap_err().is_signed_out());
        assert!(!decode::<Session>(502, b"<html>").unwrap_err().is_signed_out());
        assert_eq!(decode::<Session>(502, b"<html>").unwrap_err().to_string(), "Epic answered HTTP 502");
    }

    #[test]
    fn sessions_and_device_codes_parse_and_hide_tokens() {
        let body = br#"{"access_token":"eg1~SECRETACCESS","expires_in":7200,"expires_at":"2026-12-12T15:00:00.000Z","token_type":"bearer","refresh_token":"eg1~SECRETREFRESH","refresh_expires":1987200,"refresh_expires_at":"2027-01-04T13:00:00.000Z","account_id":"acc123","client_id":"34a02cf8f4414e29b15921876da36f9a","internal_client":true,"client_service":"launcher","displayName":"Ember","app":"launcher","in_app_id":"acc123"}"#;
        let mut s: Session = decode(200, body).unwrap();
        s.received_at = 1000;
        assert_eq!(s.display_name, "Ember");
        assert_eq!(s.account_id, "acc123");
        assert_eq!(s.refresh_expires, 1987200);
        assert!(s.fresh(1000 + 7000, 60));
        assert!(!s.fresh(1000 + 7150, 60));
        let shown = format!("{s:?}");
        assert!(!shown.contains("SECRET"), "{shown}");
        let d: DeviceLogin = decode(200, br#"{"user_code":"DHFNSWWK","device_code":"dc-secret","verification_uri":"https://www.epicgames.com/activate","verification_uri_complete":"https://www.epicgames.com/activate?userCode=DHFNSWWK","prompt":"login","expires_in":600,"interval":10,"client_id":"98f7e42c2e3a4f86a74eb43fbb41ed39"}"#).unwrap();
        assert_eq!(d.user_code, "DHFNSWWK");
        assert_eq!(d.interval, 10);
        assert!(!format!("{d:?}").contains("dc-secret"));
    }

    /// Live: Epic still lets Hearth start a device sign-in (no account
    /// needed). `HEARTH_TEST_EPIC=1 cargo test -p hearth-epic -- --ignored`.
    #[tokio::test]
    #[ignore]
    async fn live_device_login_starts_and_waits() {
        if std::env::var_os("HEARTH_TEST_EPIC").is_none() {
            return;
        }
        let c = Client::new("test").unwrap();
        let d = c.start_device_login().await.unwrap();
        assert!(d.verification_uri_complete.contains(&d.user_code));
        assert!(matches!(c.poll_device_login(&d).await.unwrap(), Poll::Waiting));
    }
}
