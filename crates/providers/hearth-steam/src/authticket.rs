//! Auth session tickets (`ISteamUser::GetAuthSessionTicket`): what a game
//! hands its online service so the service can ask Valve "is this really
//! that account, and does it own the game?".
//!
//! As Steam's client does (protocol facts from node-steam-user's
//! `appauth.js`, a client that talks to Valve, not an emulator):
//! - Valve pushes game connect tokens to the logged-in client
//!   (`CMsgClientGameConnectTokens`); each ticket uses one.
//! - Ticket, little-endian: u32 token length, the token; u32 24 and the
//!   24-byte session header (1, 2, external IPv4, 0, ms since connect,
//!   tickets made so far); u32 length and Valve's signed app ownership
//!   ticket.
//! - The client registers its live tickets with Valve
//!   (`CMsgClientAuthList`, each with the CRC-32 of the ticket's token +
//!   header part) and Valve acknowledges (`CMsgClientAuthListAck`). A
//!   cancelled ticket is dropped from the next list.
//!
//! - Web API tickets (`ISteamUser::GetAuthTicketForWebApi`, checked by a
//!   game's web service through `ISteamUserAuth/AuthenticateUserTicket`)
//!   are the same ticket with three differences (SteamKit2's
//!   `SteamAuthTicket.cs`, `TicketType.WebApiTicket = 5`): the header's
//!   second word is 5 instead of 2 (`AuthSession`), the registered
//!   `CMsgAuthTicket` carries `server_secret = "str:<identity>\0"`, and the
//!   ticket is padded with random bytes to 2560 bytes.
//!
//! Nothing here is invented: the token and the ownership ticket are Valve's,
//! and Valve checks the ticket when the game's server asks.

use crate::Result;
use std::collections::VecDeque;
use std::time::Instant;
use steam_vent::{Connection, ConnectionTrait};
use steam_vent_proto_steam::steammessages_base::CMsgAuthTicket;
use steam_vent_proto_steam::steammessages_clientserver::{CMsgClientAuthList, CMsgClientAuthListAck, CMsgClientGameConnectTokens};

/// CRC-32 (IEEE 802.3, reflected, as zlib's `crc32`).
pub fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

/// One ticket's bytes and the part Valve is told about (token + session
/// header), whose CRC-32 identifies the ticket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Built {
    pub ticket: Vec<u8>,
    pub auth_part: Vec<u8>,
}

impl Built {
    pub fn crc(&self) -> u32 {
        crc32(&self.auth_part)
    }
}

/// Ticket type in the session header: an auth session ticket.
pub const TYPE_SESSION: u32 = 2;
/// Ticket type in the session header: a web API ticket.
pub const TYPE_WEB_API: u32 = 5;
/// Size every web API ticket is padded to (`GetTicketForWebApiResponse_t`
/// holds at most this many bytes).
pub const WEB_API_SIZE: usize = 2560;

/// What a web API ticket's `CMsgAuthTicket.server_secret` holds: the
/// identity the game's web service will check, as `str:<identity>` + NUL.
/// None for an empty identity (as Steam's client: no secret then).
pub fn server_secret(identity: &str) -> Option<Vec<u8>> {
    (!identity.is_empty()).then(|| format!("str:{identity}\0").into_bytes())
}

/// Pads a web API ticket to [`WEB_API_SIZE`] with `fill` bytes (random in
/// use). A ticket already that long or longer is left alone.
pub fn pad_web_api(ticket: &mut Vec<u8>, fill: impl FnOnce(&mut [u8])) {
    let start = ticket.len();
    if start < WEB_API_SIZE {
        ticket.resize(WEB_API_SIZE, 0);
        fill(&mut ticket[start..]);
    }
}

fn random_fill(b: &mut [u8]) {
    use std::io::Read;
    if std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(b)).is_err() {
        // Padding only: Valve reads the ticket by its length fields.
        tracing::warn!("no /dev/urandom: web API ticket padded with zeros");
    }
}

/// Builds an auth session ticket from Valve's token and ownership ticket.
pub fn build(gc_token: &[u8], public_ipv4: u32, ms_since_connect: u32, count: u32, ownership: &[u8]) -> Built {
    build_typed(gc_token, TYPE_SESSION, public_ipv4, ms_since_connect, count, ownership)
}

/// Builds a ticket of `ticket_type` ([`TYPE_SESSION`] or [`TYPE_WEB_API`]),
/// unpadded.
pub fn build_typed(gc_token: &[u8], ticket_type: u32, public_ipv4: u32, ms_since_connect: u32, count: u32, ownership: &[u8]) -> Built {
    let mut t = Vec::with_capacity(4 + gc_token.len() + 28 + 4 + ownership.len());
    t.extend((gc_token.len() as u32).to_le_bytes());
    t.extend(gc_token);
    t.extend(24u32.to_le_bytes());
    for v in [1u32, ticket_type, public_ipv4, 0, ms_since_connect, count] {
        t.extend(v.to_le_bytes());
    }
    let auth_len = t.len();
    t.extend((ownership.len() as u32).to_le_bytes());
    t.extend(ownership);
    Built { auth_part: t[..auth_len].to_vec(), ticket: t }
}

/// The client's side of auth tickets on one connection.
pub struct AuthTickets {
    conn: Connection,
    tokens: VecDeque<Vec<u8>>,
    active: Vec<CMsgAuthTicket>,
    seq_me: u32,
    seq_them: u32,
    count: u32,
    connected: Instant,
}

impl AuthTickets {
    /// Takes the game connect tokens Valve already pushed (they arrive
    /// right after logon, before anyone listens).
    pub fn new(conn: Connection) -> AuthTickets {
        let mut tokens = VecDeque::new();
        for raw in conn.take_unprocessed() {
            if let Ok(m) = raw.into_message::<CMsgClientGameConnectTokens>() {
                tokens.extend(m.tokens);
            }
        }
        tracing::debug!(tokens = tokens.len(), "game connect tokens from logon");
        AuthTickets { conn, tokens, active: Vec::new(), seq_me: 0, seq_them: 0, count: 0, connected: Instant::now() }
    }

    pub fn tokens_left(&self) -> usize {
        self.tokens.len()
    }

    /// A new ticket for `appid`, registered with Valve. Waits up to 10 s
    /// for a token when none is left. Returns the ticket and Valve's ack
    /// (whether Valve listed its CRC).
    pub async fn create(&mut self, appid: u32, ownership: &[u8]) -> Result<(Built, bool)> {
        self.create_for(appid, ownership, None).await
    }

    /// A new web API ticket for `appid` and the web service `identity`
    /// (may be empty), registered with Valve and padded to [`WEB_API_SIZE`].
    pub async fn create_web(&mut self, appid: u32, ownership: &[u8], identity: &str) -> Result<(Built, bool)> {
        self.create_for(appid, ownership, Some(identity)).await
    }

    async fn create_for(&mut self, appid: u32, ownership: &[u8], web: Option<&str>) -> Result<(Built, bool)> {
        if self.tokens.is_empty() {
            let next = self.conn.one::<CMsgClientGameConnectTokens>();
            if let Ok(Ok(m)) = tokio::time::timeout(std::time::Duration::from_secs(10), next).await {
                self.tokens.extend(m.tokens);
            }
        }
        let token = self.tokens.pop_front().ok_or_else(|| crate::SteamError::Content("Steam sent no game connect token".into()))?;
        let ip = match self.conn.public_ip() {
            Some(std::net::IpAddr::V4(v4)) => u32::from(v4),
            _ => 0,
        };
        self.count += 1;
        let kind = if web.is_some() { TYPE_WEB_API } else { TYPE_SESSION };
        let mut built = build_typed(&token, kind, ip, self.connected.elapsed().as_millis() as u32, self.count, ownership);
        let mut t = CMsgAuthTicket::new();
        t.set_estate(0);
        t.set_steamid(0);
        t.set_gameid(u64::from(appid));
        t.set_h_steam_pipe(1);
        t.set_ticket_crc(built.crc());
        t.set_ticket(built.auth_part.clone());
        if let Some(secret) = web.and_then(server_secret) {
            t.set_server_secret(secret);
        }
        if web.is_some() {
            pad_web_api(&mut built.ticket, random_fill);
        }
        self.active.push(t);
        let ack = self.send_list(appid).await?;
        let listed = ack.ticket_crc.contains(&built.crc());
        Ok((built, listed))
    }

    /// Drops a ticket (by CRC) and tells Valve. False if it was not active.
    pub async fn cancel(&mut self, appid: u32, crc: u32) -> Result<bool> {
        let before = self.active.len();
        self.active.retain(|t| t.ticket_crc() != crc);
        if self.active.len() == before {
            return Ok(false);
        }
        self.send_list(appid).await?;
        Ok(true)
    }

    async fn send_list(&mut self, appid: u32) -> Result<CMsgClientAuthListAck> {
        let req = auth_list(&self.active, self.tokens.len() as u32, self.seq_me, self.seq_them, appid);
        self.seq_me = req.message_sequence();
        let ack: CMsgClientAuthListAck = self.conn.job(req).await?;
        self.seq_them = ack.message_sequence();
        Ok(ack)
    }
}

/// Largest user data a game may put into an encrypted app ticket.
pub const MAX_USERDATA: usize = 1024;

/// An encrypted app ticket for `appid` (`ISteamUser::RequestEncryptedAppTicket`):
/// Valve encrypts it with the game developer's key, so only the game's own
/// servers can read it. Returns Valve's result and the ticket as the
/// serialized `EncryptedAppTicket` message (what Steam's client hands the
/// game; empty unless the result is OK).
pub async fn encrypted_app_ticket(conn: &Connection, appid: u32, userdata: &[u8]) -> Result<(i32, Vec<u8>)> {
    use steam_vent_proto_common::protobuf::Message;
    use steam_vent_proto_steam::steammessages_clientserver::{CMsgClientRequestEncryptedAppTicket, CMsgClientRequestEncryptedAppTicketResponse};
    if userdata.len() > MAX_USERDATA {
        return Err(crate::SteamError::Content("encrypted app ticket user data too long".into()));
    }
    let mut req = CMsgClientRequestEncryptedAppTicket::new();
    req.set_app_id(appid);
    req.set_userdata(userdata.to_vec());
    let resp: CMsgClientRequestEncryptedAppTicketResponse = conn.job(req).await?;
    if resp.app_id() != appid {
        return Err(crate::SteamError::Content(format!("Steam sent an encrypted ticket for app {}", resp.app_id())));
    }
    let bytes = match resp.encrypted_app_ticket.as_ref() {
        Some(t) if resp.eresult() == 1 => t.write_to_bytes().map_err(|e| crate::SteamError::Content(e.to_string()))?,
        _ => Vec::new(),
    };
    Ok((resp.eresult(), bytes))
}

/// Logs Valve's word each time a game's server checked one of this
/// connection's tickets (`CMsgClientTicketAuthComplete`; response 0 = OK).
pub fn log_auth_results(conn: Connection, appid: u32) {
    use futures_util::StreamExt;
    use steam_vent_proto_steam::steammessages_clientserver::CMsgClientTicketAuthComplete;
    tokio::spawn(async move {
        let mut s = Box::pin(conn.on::<CMsgClientTicketAuthComplete>());
        while let Some(Ok(m)) = s.next().await {
            tracing::info!(appid, game = m.game_id(), response = m.eauth_session_response(), estate = m.estate(), crc = m.ticket_crc(), "Steam: a game server checked a ticket (response 0 = OK)");
        }
    });
}

/// The `CMsgClientAuthList` Steam's client sends: every live ticket, the
/// apps they are for (plus `appid`), sequence numbers.
pub fn auth_list(active: &[CMsgAuthTicket], tokens_left: u32, seq_me: u32, seq_them: u32, appid: u32) -> CMsgClientAuthList {
    let mut m = CMsgClientAuthList::new();
    m.set_tokens_left(tokens_left);
    m.set_last_request_seq(seq_me);
    m.set_last_request_seq_from_server(seq_them);
    m.tickets = active.to_vec();
    let mut apps: Vec<u32> = active.iter().map(|t| t.gameid() as u32).collect();
    apps.push(appid);
    apps.sort_unstable();
    apps.dedup();
    m.app_ids = apps;
    m.set_message_sequence(seq_me + 1);
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    /// at-crc: the standard CRC-32 check values.
    #[test]
    fn crc32_is_ieee() {
        assert_eq!(crc32(b""), 0);
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32(b"The quick brown fox jumps over the lazy dog"), 0x414F_A339);
    }

    /// at-layout: the ticket is token, 24-byte header, ownership ticket, in
    /// that order, little-endian; Valve is told about token + header only.
    #[test]
    fn ticket_layout() {
        let token = [0xA1u8; 20];
        let own = [0x0Bu8; 50];
        let b = build(&token, 0x0102_0304, 777, 3, &own);
        assert_eq!(b.ticket.len(), 4 + 20 + 4 + 24 + 4 + 50);
        assert_eq!(&b.ticket[0..4], &20u32.to_le_bytes());
        assert_eq!(&b.ticket[4..24], &token);
        assert_eq!(&b.ticket[24..28], &24u32.to_le_bytes());
        let hdr: Vec<u32> = b.ticket[28..52].chunks(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect();
        assert_eq!(hdr, [1, 2, 0x0102_0304, 0, 777, 3]);
        assert_eq!(&b.ticket[52..56], &50u32.to_le_bytes());
        assert_eq!(&b.ticket[56..], &own);
        assert_eq!(b.auth_part, b.ticket[..52].to_vec());
        assert_eq!(b.crc(), crc32(&b.ticket[..52]));
        assert_ne!(build(&token, 0x0102_0304, 777, 4, &own).crc(), b.crc(), "each ticket differs");
    }

    /// at-web: a web API ticket differs from a session ticket only in its
    /// type word (5), the identity secret Valve is told, and the padding.
    #[test]
    fn web_api_ticket() {
        let token = [0xA1u8; 20];
        let own = [0x0Bu8; 50];
        let s = build(&token, 9, 777, 3, &own);
        let mut w = build_typed(&token, TYPE_WEB_API, 9, 777, 3, &own);
        assert_eq!(&w.ticket[32..36], &5u32.to_le_bytes());
        assert_eq!(&s.ticket[32..36], &2u32.to_le_bytes());
        assert_eq!((&w.ticket[..32], &w.ticket[36..]), (&s.ticket[..32], &s.ticket[36..]), "only the type word differs");
        assert_ne!(w.crc(), s.crc());
        let raw = w.ticket.len();
        pad_web_api(&mut w.ticket, |b| b.fill(0xEE));
        assert_eq!(w.ticket.len(), WEB_API_SIZE);
        assert!(w.ticket[raw..].iter().all(|&b| b == 0xEE));
        assert_eq!(w.auth_part, w.ticket[..52].to_vec(), "padding is not part of what Valve is told");
        let mut long = vec![1u8; WEB_API_SIZE + 3];
        pad_web_api(&mut long, |_| panic!("no fill"));
        assert_eq!(long.len(), WEB_API_SIZE + 3);
        assert_eq!(server_secret("nikki-web").as_deref(), Some(&b"str:nikki-web\0"[..]));
        assert_eq!(server_secret(""), None);
    }

    /// at-list: the list names every live ticket and its apps, with
    /// sequence numbers that move on.
    #[test]
    fn auth_list_fields() {
        let mut t = CMsgAuthTicket::new();
        t.set_gameid(335300);
        t.set_ticket_crc(9);
        let m = auth_list(&[t.clone()], 2, 4, 7, 335300);
        assert_eq!((m.tokens_left(), m.last_request_seq(), m.last_request_seq_from_server(), m.message_sequence()), (2, 4, 7, 5));
        assert_eq!(m.tickets, vec![t]);
        assert_eq!(m.app_ids, vec![335300]);
        let empty = auth_list(&[], 0, 5, 7, 335300);
        assert!(empty.tickets.is_empty());
        assert_eq!(empty.app_ids, vec![335300], "a cancel still names the app");
    }
}
