# Phase 2 plan: Steam sign-in (approved 2026-12-07)

The user gave blanket approval ("you have my approval for anything you need
to do"), so this plan is a record, not a gate.

## Goal and acceptance criteria (build prompt §12, Phase 2)

- A real Steam account signs in **from the Hearth window**, with every Steam
  Guard mode: email code, authenticator (mobile app) code, mobile-app
  approval; QR sign-in if Steam accepts it from Hearth (see QR below).
- Only the **refresh token** is kept (hearth-secrets); the password never
  leaves memory and is never logged.
- **Silent re-login after a restart**: Hearth starts, finds the token,
  signs in without asking. Checked with `hearth steam relogin` (CLI) and by
  restarting the window.
- Proof it is a real session: after sign-in, show the account's owned game
  count from `IPlayerService/GetOwnedGames` (real data, no library UI yet).
- Sign out removes the refresh token and the Steam Guard machine token.

## Libraries (built on this FreeBSD 15.1 box, 2026-12-07)

| Crate | Version | Use | FreeBSD notes |
|---|---|---|---|
| steam-vent | 0.5.0 | CM connection, password login, refresh-token logon (`Connection::access`), service methods | builds; TLS through rustls + aws-lc-rs (C part compiled with base clang) |
| steam-vent-proto-steam | 0.5.2 | QR + poll messages, GetOwnedGames | pure Rust (protobuf) |
| iced | 0.14.0 (features tokio, qr_code) | the window | builds; wgpu (Vulkan) with tiny-skia software fallback, X11 + Wayland |
| tokio | 1.x | async runtime (steam-vent needs it; iced runs on it) | kqueue |
| base64, serde_json | | read `exp`/`sub` from the refresh token (a JWT) | pure Rust |

## How the pieces fit

- `hearth-core::auth`: `LoginFlow` (the build prompt §4 state machine:
  `NeedCredentials`, `NeedSteamGuardCode{kind}`, `WaitingForMobileApproval`,
  `ShowQr{data}`, `Done`) and `LoginInput`. Shared by all stores.
- `hearth-core::db`: accounts rows (provider, steamid, account name, state,
  `secret_ref`), no tokens in SQLite.
- `providers/hearth-steam`:
  - password flow: `Connection::login` with a Hearth confirmation handler
    that reports which Steam Guard mode Steam asks for, waits for the code
    from the window, and hands it to steam-vent's public
    `UserProvidedAuthConfirmationHandler` (its token type is private).
    Mobile approval races the code (steam-vent polls in parallel).
  - Steam Guard machine token: steam-vent's `GuardDataStore` trait,
    implemented on hearth-secrets (not steam-vent's plain JSON cache file).
  - refresh token: after login, `connection.access_token()` is the refresh
    token steam-vent logged on with; stored as `steam:refresh:<account>`.
  - silent re-login: `Connection::access(account, refresh_token)` after
    checking the token's `exp`.
  - QR: `IAuthenticationService.BeginAuthSessionViaQR` +
    `PollAuthSessionStatus` sent over `Connection::anonymous` (steam-vent's
    pre-login connection cannot send service methods). If Steam refuses it,
    the window says QR is unavailable; no fake fallback.
- `apps/hearth`: `hearth` opens the Desktop window (Phase 2: the Accounts
  page only); `hearth steam status|relogin|logout` for checks;
  `hearth --doctor` unchanged.

## Notices

First start shows the one-time notice (build prompt §10): Hearth talks to
Steam's servers through an unofficial client library; use at your own risk.
Accepted state lives in `config.toml` (`[notices] unofficial_api = true`).
