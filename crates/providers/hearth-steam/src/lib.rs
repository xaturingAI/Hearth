//! Steam provider, Phase 2: sign-in (password + every Steam Guard mode, QR),
//! refresh-token persistence and silent re-login. Phase 3: owned library
//! with store artwork names (`library`) and the local install scan (`local`).
//!
//! Protocol: Steam's CM servers through the `steam-vent` crate. Steam Guard
//! machine tokens and refresh tokens live in hearth-secrets; SQLite only
//! records which account is signed in.

pub mod appinfo;
pub mod authticket;
pub mod content;
pub mod launch_options;
pub mod library;
pub mod local;
pub mod stats;
pub mod token;

use hearth_core::auth::{CodeKind, LoginFlow, LoginInput};
use hearth_core::db::{AccountRow, unix_now};
use hearth_core::models::{AuthState, ProviderId};
use hearth_core::redact::Redacted;
use hearth_secrets::SecretStore;
use std::sync::Arc;
use std::time::Duration;
use steam_vent::auth::{
    AuthConfirmationHandler, ConfirmationAction, ConfirmationMethod, ConfirmationMethodClass, GuardDataStore,
    GuardTokenType, UserProvidedAuthConfirmationHandler,
};
use steam_vent::{Connection, ConnectionTrait, ServerList};
use steam_vent_proto_steam::steammessages_auth_steamclient::{
    CAuthentication_BeginAuthSessionViaQR_Request, CAuthentication_DeviceDetails,
    CAuthentication_PollAuthSessionStatus_Request, EAuthTokenPlatformType,
};
use steam_vent_proto_steam::steammessages_player_steamclient::CPlayer_GetOwnedGames_Request;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

/// Name Steam shows for this device in "authorized devices".
const DEVICE_NAME: &str = "Hearth (FreeBSD)";

#[derive(Debug, thiserror::Error)]
pub enum SteamError {
    #[error("cannot reach Steam: {0}")]
    Discover(String),
    #[error("Steam sign-in failed: {0}")]
    Connection(#[from] steam_vent::ConnectionError),
    #[error("Steam request failed: {0}")]
    Network(#[from] steam_vent::NetworkError),
    #[error("saving or reading the sign-in token failed: {0}")]
    Secrets(#[from] hearth_secrets::SecretError),
    #[error("database: {0}")]
    Db(#[from] hearth_core::db::DbError),
    #[error("stored token: {0}")]
    Token(#[from] token::TokenError),
    #[error("no saved Steam sign-in")]
    NotSignedIn,
    #[error("the saved Steam sign-in has expired; sign in again")]
    Expired,
    #[error("sign-in cancelled")]
    Cancelled,
    #[error("QR sign-in is not available: {0}")]
    QrUnavailable(String),
    #[error("the QR code expired before it was approved")]
    QrTimeout,
    #[error("{0}")]
    Content(String),
}

pub type Result<T> = std::result::Result<T, SteamError>;

/// A finished sign-in, with real data from the session as proof.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignedIn {
    pub account: String,
    pub steam_id: u64,
    pub games_owned: u32,
}

fn refresh_key(account: &str) -> String {
    format!("steam:refresh:{account}")
}

fn guard_key(account: &str) -> String {
    format!("steam:guard:{account}")
}

// ------------------------------------------------------------ guard data

/// Steam Guard machine tokens ("remember this device") in hearth-secrets,
/// instead of steam-vent's plain JSON cache file.
struct SecretsGuardStore(Arc<dyn SecretStore>);

impl GuardDataStore for SecretsGuardStore {
    type Err = hearth_secrets::SecretError;

    async fn store(&mut self, account: &str, machine_token: String) -> std::result::Result<(), Self::Err> {
        let (s, k) = (self.0.clone(), guard_key(account));
        blocking(move || s.set(&k, &machine_token)).await
    }

    async fn load(&mut self, account: &str) -> std::result::Result<Option<String>, Self::Err> {
        let (s, k) = (self.0.clone(), guard_key(account));
        Ok(blocking(move || s.get(&k)).await?.map(|r| r.expose().clone()))
    }
}

/// Secret stores may block (file I/O, D-Bus); keep them off async threads.
async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> hearth_secrets::Result<T> + Send + 'static,
) -> hearth_secrets::Result<T> {
    tokio::task::spawn_blocking(f).await.unwrap_or_else(|e| Err(hearth_secrets::SecretError::Keyring(e.to_string())))
}

// ---------------------------------------------- Steam Guard from the window

/// Tells the window which Steam Guard step Steam wants and waits for its
/// answer. The code itself is handed to steam-vent's public
/// `UserProvidedAuthConfirmationHandler` (its token type is private).
struct WindowGuardHandler {
    events: UnboundedSender<LoginFlow>,
    inputs: UnboundedReceiver<LoginInput>,
}

impl AuthConfirmationHandler for WindowGuardHandler {
    async fn handle_confirmation(mut self, allowed: &[ConfirmationMethod]) -> Option<ConfirmationAction> {
        let approve = allowed.iter().any(|m| m.class() == ConfirmationMethodClass::Confirmation);
        // steam-vent's handler answers the first method with a token type; ask for that one.
        let Some(method) = allowed.iter().find(|m| m.token_type().is_some()) else {
            if approve {
                let _ = self.events.send(LoginFlow::WaitingForMobileApproval);
                // steam-vent keeps polling; the approval ends the login.
                return Some(ConfirmationAction::None);
            }
            return None;
        };
        let kind = match method.token_type() {
            Some(GuardTokenType::Email) => CodeKind::Email { hint: method.confirmation_details().to_owned() },
            _ => CodeKind::Authenticator,
        };
        let _ = self.events.send(LoginFlow::NeedSteamGuardCode { kind, also_approve: approve });
        loop {
            match self.inputs.recv().await {
                Some(LoginInput::Code(code)) => {
                    let line = format!("{}\n", code.expose().trim());
                    let feed = UserProvidedAuthConfirmationHandler::new(std::io::Cursor::new(line.into_bytes()), tokio::io::sink());
                    return feed.handle_confirmation(allowed).await;
                }
                Some(LoginInput::Cancel) | None => return Some(ConfirmationAction::Abort),
                Some(LoginInput::Credentials { .. }) => continue,
            }
        }
    }
}

// ------------------------------------------------------------- the service

/// Steam sign-in for one Hearth installation.
#[derive(Clone)]
pub struct SteamAuth {
    secrets: Arc<dyn SecretStore>,
}

impl SteamAuth {
    pub fn new(secrets: Arc<dyn SecretStore>) -> Self {
        Self { secrets }
    }

    async fn servers() -> Result<ServerList> {
        ServerList::discover().await.map_err(|e| SteamError::Discover(e.to_string()))
    }

    /// Password sign-in. Steam Guard steps go out on `events`; codes and
    /// cancel come back on `inputs`. The password is only used for this call.
    pub async fn sign_in_password(
        &self,
        account: &str,
        password: Redacted<String>,
        events: UnboundedSender<LoginFlow>,
        inputs: UnboundedReceiver<LoginInput>,
    ) -> Result<(SignedIn, AccountRow)> {
        let servers = Self::servers().await?;
        let handler = WindowGuardHandler { events, inputs };
        let conn = match Connection::login(
            &servers,
            account,
            password.expose(),
            SecretsGuardStore(self.secrets.clone()),
            handler,
        )
        .await
        {
            Err(steam_vent::ConnectionError::Aborted) => return Err(SteamError::Cancelled),
            other => other?,
        };
        // steam-vent logs on with the refresh token; that is what we keep.
        let refresh = conn.access_token().ok_or(SteamError::NotSignedIn)?.to_owned();
        self.finish(account, refresh, &conn).await
    }

    /// QR sign-in: the window shows each `ShowQr` code; the user scans it in
    /// the Steam Mobile app. Steam's pre-login messages are sent over an
    /// anonymous session; if Steam refuses that, QR is reported unavailable.
    pub async fn sign_in_qr(&self, events: UnboundedSender<LoginFlow>, mut inputs: UnboundedReceiver<LoginInput>) -> Result<(SignedIn, AccountRow)> {
        let servers = Self::servers().await?;
        let anon = Connection::anonymous(&servers).await?;
        let mut details = CAuthentication_DeviceDetails::new();
        details.set_device_friendly_name(DEVICE_NAME.into());
        details.set_platform_type(EAuthTokenPlatformType::k_EAuthTokenPlatformType_SteamClient);
        let mut req = CAuthentication_BeginAuthSessionViaQR_Request::new();
        req.set_device_friendly_name(DEVICE_NAME.into());
        req.set_platform_type(EAuthTokenPlatformType::k_EAuthTokenPlatformType_SteamClient);
        req.device_details = Some(details).into();
        let begin = anon.service_method(req).await.map_err(|e| SteamError::QrUnavailable(e.to_string()))?;
        let (mut client_id, request_id) = (begin.client_id(), begin.request_id().to_vec());
        let interval = Duration::from_secs_f32(begin.interval().clamp(1.0, 10.0));
        let _ = events.send(LoginFlow::ShowQr { data: begin.challenge_url().to_owned() });

        // Steam rotates the QR code; give up after ~3 minutes like the client.
        let deadline = tokio::time::Instant::now() + Duration::from_secs(180);
        loop {
            tokio::select! {
                input = inputs.recv() => {
                    if matches!(input, Some(LoginInput::Cancel) | None) {
                        return Err(SteamError::Cancelled);
                    }
                }
                _ = tokio::time::sleep(interval) => {
                    if tokio::time::Instant::now() > deadline {
                        return Err(SteamError::QrTimeout);
                    }
                    let mut poll = CAuthentication_PollAuthSessionStatus_Request::new();
                    poll.set_client_id(client_id);
                    poll.set_request_id(request_id.clone());
                    let r = anon.service_method(poll).await?;
                    if r.has_new_challenge_url() {
                        client_id = r.new_client_id();
                        let _ = events.send(LoginFlow::ShowQr { data: r.new_challenge_url().to_owned() });
                    }
                    if r.has_refresh_token() {
                        let account = r.account_name().to_owned();
                        let refresh = r.refresh_token().to_owned();
                        if let Some(g) = r.new_guard_data.clone() {
                            let (s, k) = (self.secrets.clone(), guard_key(&account));
                            blocking(move || s.set(&k, &g)).await?;
                        }
                        let conn = Connection::access(&servers, &account, &refresh).await?;
                        return self.finish(&account, refresh, &conn).await;
                    }
                }
            }
        }
    }

    /// Silent re-login with the saved refresh token (Hearth start-up).
    pub async fn sign_in_saved(&self, account: &str) -> Result<(SignedIn, AccountRow)> {
        let (conn, refresh) = self.saved_connection(account).await?;
        self.finish(account, refresh, &conn).await
    }

    /// A logged-on CM session from the saved refresh token, for library
    /// requests. No password, no Steam Guard.
    pub async fn session(&self, account: &str) -> Result<Connection> {
        Ok(self.saved_connection(account).await?.0)
    }

    async fn saved_connection(&self, account: &str) -> Result<(Connection, String)> {
        let (s, k) = (self.secrets.clone(), refresh_key(account));
        let refresh = blocking(move || s.get(&k)).await?.ok_or(SteamError::NotSignedIn)?;
        let claims = token::claims(refresh.expose())?;
        if claims.expired(unix_now(), 60) {
            return Err(SteamError::Expired);
        }
        let servers = Self::servers().await?;
        let conn = Connection::access(&servers, account, refresh.expose()).await?;
        Ok((conn, refresh.expose().clone()))
    }

    /// Stores the token, then proves the session with a real request.
    async fn finish(&self, account: &str, refresh: String, conn: &Connection) -> Result<(SignedIn, AccountRow)> {
        let (s, k) = (self.secrets.clone(), refresh_key(account));
        blocking(move || s.set(&k, &refresh)).await?;
        let steam_id: u64 = conn.steam_id().into();
        let req = CPlayer_GetOwnedGames_Request {
            steamid: Some(steam_id),
            include_appinfo: Some(false),
            include_played_free_games: Some(true),
            ..Default::default()
        };
        let games = conn.service_method(req).await?;
        let signed = SignedIn { account: account.to_owned(), steam_id, games_owned: games.game_count() };
        let row = AccountRow {
            provider: ProviderId::Steam,
            account_id: steam_id.to_string(),
            display_name: Some(account.to_owned()),
            state: AuthState::SignedIn,
            secret_ref: Some(refresh_key(account)),
        };
        tracing::info!(account, steam_id, games = signed.games_owned, "signed in to Steam");
        Ok((signed, row))
    }

    /// Removes the refresh token and the Steam Guard machine token.
    pub async fn sign_out(&self, account: &str) -> Result<AccountRow> {
        for key in [refresh_key(account), guard_key(account)] {
            let s = self.secrets.clone();
            blocking(move || s.delete(&key)).await?;
        }
        Ok(AccountRow {
            provider: ProviderId::Steam,
            account_id: String::new(),
            display_name: Some(account.to_owned()),
            state: AuthState::SignedOut,
            secret_ref: None,
        })
    }

    /// Expiry of the saved token (Unix seconds), without contacting Steam.
    pub fn saved_token_expiry(&self, account: &str) -> Result<Option<i64>> {
        let tok = self.secrets.get(&refresh_key(account))?.ok_or(SteamError::NotSignedIn)?;
        Ok(token::claims(tok.expose())?.exp)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> (tempfile::TempDir, Arc<dyn SecretStore>) {
        let dir = tempfile::tempdir().unwrap();
        let s: Arc<dyn SecretStore> = Arc::new(hearth_secrets::FileStore::open(&dir.path().join("s")).unwrap());
        (dir, s)
    }

    #[tokio::test]
    async fn guard_data_lives_in_hearth_secrets() {
        let (_d, s) = store();
        let mut g = SecretsGuardStore(s.clone());
        assert_eq!(g.load("alice").await.unwrap(), None);
        g.store("alice", "machine-token".into()).await.unwrap();
        assert_eq!(g.load("alice").await.unwrap().as_deref(), Some("machine-token"));
        assert_eq!(s.get("steam:guard:alice").unwrap().unwrap().expose(), "machine-token");
    }

    #[tokio::test]
    async fn sign_out_removes_both_tokens() {
        let (_d, s) = store();
        s.set("steam:refresh:alice", "r").unwrap();
        s.set("steam:guard:alice", "g").unwrap();
        let auth = SteamAuth::new(s.clone());
        let row = auth.sign_out("alice").await.unwrap();
        assert_eq!(row.state, AuthState::SignedOut);
        assert!(s.get("steam:refresh:alice").unwrap().is_none());
        assert!(s.get("steam:guard:alice").unwrap().is_none());
    }

    #[tokio::test]
    async fn saved_sign_in_needs_a_token() {
        let (_d, s) = store();
        let auth = SteamAuth::new(s);
        assert!(matches!(auth.sign_in_saved("nobody").await, Err(SteamError::NotSignedIn)));
    }
}
