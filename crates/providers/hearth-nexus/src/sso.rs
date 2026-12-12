//! Nexus SSO for applications (Nexus-Mods/sso-integration-demo `demo.html`):
//! open `wss://sso.nexusmods.com`, send `{id, token, protocol: 2}`, open
//! `https://www.nexusmods.com/sso?id=<id>&application=<slug>` in the user's
//! browser, and wait for `{"success":true,"data":{"api_key":"..."}}`.
//! The application slug is issued by Nexus Mods staff; until Hearth has
//! one, SSO is off and users paste their personal API key instead.

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;

const SSO_SOCKET: &str = "wss://sso.nexusmods.com";

/// A random UUID v4 (from /dev/urandom; no extra crate).
pub fn new_id() -> String {
    let mut b = [0u8; 16];
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        use std::io::Read;
        let _ = f.read_exact(&mut b);
    }
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32])
}

pub fn browser_url(id: &str, slug: &str) -> String {
    format!("https://www.nexusmods.com/sso?id={id}&application={slug}")
}

/// Runs the SSO exchange. `open_browser(url)` is called once the socket is
/// ready; returns the user's API key once they approve on the website.
pub async fn sign_in(slug: &str, open_browser: impl FnOnce(&str)) -> Result<String, String> {
    let (mut ws, _) = tokio_tungstenite::connect_async(SSO_SOCKET).await.map_err(|e| format!("Nexus SSO: {e}"))?;
    let id = new_id();
    ws.send(Message::Text(json!({ "id": id, "token": null, "protocol": 2 }).to_string().into())).await.map_err(|e| e.to_string())?;
    let mut opened = Some(open_browser);
    let mut ping = tokio::time::interval(std::time::Duration::from_secs(30));
    // Give the user 10 minutes to sign in on the website.
    let deadline = tokio::time::sleep(std::time::Duration::from_secs(600));
    tokio::pin!(deadline);
    loop {
        tokio::select! {
            _ = &mut deadline => return Err("Nexus sign-in timed out".into()),
            _ = ping.tick() => { let _ = ws.send(Message::Ping(Vec::new().into())).await; }
            msg = ws.next() => {
                let Some(msg) = msg else { return Err("Nexus SSO closed the connection".into()) };
                let text = match msg.map_err(|e| e.to_string())? {
                    Message::Text(t) => t.to_string(),
                    _ => continue,
                };
                let v: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
                if v["success"] != json!(true) {
                    return Err(format!("Nexus SSO: {}", v["error"].as_str().unwrap_or("refused")));
                }
                if let Some(key) = v["data"]["api_key"].as_str() {
                    let _ = ws.close(None).await;
                    return Ok(key.to_owned());
                }
                // First answer: connection_token; now the browser can go.
                if let Some(open) = opened.take() {
                    open(&browser_url(&id, slug));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn ids_are_uuid_v4() {
        let a = super::new_id();
        assert_eq!(a.len(), 36);
        assert_eq!(&a[14..15], "4");
        assert_ne!(a, super::new_id());
    }
}
