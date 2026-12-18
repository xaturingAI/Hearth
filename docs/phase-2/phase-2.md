# Phase 2: Steam sign-in (built 2026-12-07; live sign-in pending the user)

Plan: `phase-2-plan.md`.

## What works

- **Window** (`hearth`, iced 0.14): Accounts page with the one-time
  unofficial-API notice, Steam card: account + password (masked), Steam
  Guard code entry (email or authenticator, with "or approve in the app"),
  mobile-approval wait, QR code sign-in, cancel, signed-in summary
  (account, SteamID, owned game count from GetOwnedGames), sign out.
  Opens on the GTX 1060 through Vulkan (wgpu) under KDE Wayland.
- **Silent re-login**: on start, the last signed-in Steam account signs in
  with its saved refresh token (expiry checked first).
- **hearth-steam**: password sign-in via `steam-vent` with a window-driven
  Steam Guard handler (codes go through steam-vent's public
  `UserProvidedAuthConfirmationHandler`); Steam Guard machine tokens and the
  refresh token in hearth-secrets (`steam:guard:<acct>`,
  `steam:refresh:<acct>`); QR sign-in over an anonymous CM session
  (`BeginAuthSessionViaQR` + `PollAuthSessionStatus`, then
  `Connection::access`); sign-out deletes both tokens.
- **hearth-core**: `auth::{LoginFlow, LoginInput, CodeKind}`, accounts rows
  in SQLite (no tokens there), `[notices]` in config.
- **CLI**: `hearth steam status | relogin | logout`.
- Menu entry: `~/.local/share/applications/hearth.desktop`.

## Checks run

- 38 tests pass (new: account rows, JWT claims, guard store in secrets,
  sign-out clears both tokens, saved sign-in needs a token); clippy clean.
- Live against Steam: `cargo run -p hearth-steam --example qr_probe`:
  Steam accepted the QR start from Hearth (challenge host s.team, 5 s poll).
- Window launched for 10 s: NVIDIA Vulkan adapter selected, no errors.
- **Accepted 2026-12-07**: the user signed in from the window (real
  account, Steam Guard); the window showed 177 owned games. After closing
  it, `hearth steam relogin` signed in again with no password (177 games);
  `hearth steam status`: saved sign-in valid ~211 more days.

## Notes

- Hearth's sign-in is a separate Steam session from the Steam client's
  (Steam lists Hearth as its own device, "Hearth (FreeBSD)" for QR). It
  does not sign the Steam client in or out.
- No Secret Service on this desktop: tokens are in the encrypted file store.
