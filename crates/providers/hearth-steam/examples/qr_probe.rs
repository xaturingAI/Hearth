//! Checks that Steam accepts a QR sign-in start from Hearth (anonymous
//! session). Signs nobody in; prints only the challenge URL's host.
use steam_vent::{Connection, ConnectionTrait, ServerList};
use steam_vent_proto_steam::steammessages_auth_steamclient::{
    CAuthentication_BeginAuthSessionViaQR_Request, EAuthTokenPlatformType,
};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let servers = ServerList::discover().await?;
    let anon = Connection::anonymous(&servers).await?;
    let mut req = CAuthentication_BeginAuthSessionViaQR_Request::new();
    req.set_device_friendly_name("Hearth (FreeBSD)".into());
    req.set_platform_type(EAuthTokenPlatformType::k_EAuthTokenPlatformType_SteamClient);
    let r = anon.service_method(req).await?;
    let url = r.challenge_url();
    let host = url.split('/').nth(2).unwrap_or("?");
    println!("QR start accepted: challenge host {host}, poll every {}s, client_id set: {}", r.interval(), r.has_client_id());
    Ok(())
}
