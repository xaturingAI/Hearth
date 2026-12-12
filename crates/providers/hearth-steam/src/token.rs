//! Steam refresh tokens are JWTs. Hearth only reads two claims, never
//! verifies or changes them: `sub` (SteamID64) and `exp` (expiry, Unix s).

use base64::Engine as _;
use base64::prelude::BASE64_URL_SAFE_NO_PAD;
use serde::Deserialize;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Claims {
    pub iss: String,
    pub sub: String,
    #[serde(default)]
    pub exp: Option<i64>,
}

impl Claims {
    pub fn steam_id(&self) -> Option<u64> {
        self.sub.parse().ok()
    }
    /// Expired, or expiring within `margin_s` seconds.
    pub fn expired(&self, now: i64, margin_s: i64) -> bool {
        self.exp.is_some_and(|e| e <= now + margin_s)
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum TokenError {
    #[error("not a JWT")]
    Malformed,
    #[error("token payload is not valid base64/JSON")]
    Payload,
    #[error("token was not issued by Steam")]
    Issuer,
}

pub fn claims(token: &str) -> Result<Claims, TokenError> {
    let payload = token.split('.').nth(1).ok_or(TokenError::Malformed)?;
    let json = BASE64_URL_SAFE_NO_PAD.decode(payload).map_err(|_| TokenError::Payload)?;
    let c: Claims = serde_json::from_slice(&json).map_err(|_| TokenError::Payload)?;
    if c.iss != "steam" {
        return Err(TokenError::Issuer);
    }
    Ok(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jwt(payload: &str) -> String {
        format!("eyJhbGciOiJFZERTQSJ9.{}.c2ln", BASE64_URL_SAFE_NO_PAD.encode(payload))
    }

    #[test]
    fn reads_sub_and_exp() {
        let c = claims(&jwt(r#"{"iss":"steam","sub":"76561198000000001","exp":2000000000}"#)).unwrap();
        assert_eq!(c.steam_id(), Some(76561198000000001));
        assert!(!c.expired(1_900_000_000, 0));
        assert!(c.expired(1_999_999_990, 60));
    }

    #[test]
    fn rejects_foreign_or_broken_tokens() {
        assert_eq!(claims(&jwt(r#"{"iss":"other","sub":"1"}"#)), Err(TokenError::Issuer));
        assert_eq!(claims("nodots"), Err(TokenError::Malformed));
        assert_eq!(claims("a.!!!.c"), Err(TokenError::Payload));
    }
}
