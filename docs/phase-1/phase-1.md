# Phase 1: Foundation (done 2026-12-07)

Plan: `phase-1-plan.md` (approved). Built and checked on FreeBSD 15.1 amd64,
Rust 1.99.1 from pkg.

## What works

- **Workspace** `launcher/`: `hearth-core`, `hearth-platform`,
  `hearth-secrets`, `hearth-runners`, `apps/hearth`.
- **hearth-core**: domain enums (match the schema CHECKs), XDG paths, TOML
  config (atomic writes, unknown keys are errors), SQLite with WAL + foreign
  keys, numbered migrations via `PRAGMA user_version` (refuses a newer schema),
  migration 1 = the approved schema, runner upsert, `Redacted<T>` for secrets.
- **hearth-platform**: uname, `sysctlbyname` (int/string), `modfind(2)`
  (finds loaded and compiled-in modules), `getmntinfo`, groups and file
  owners, Steam `libraryfolders.vdf` / `appmanifest_*.acf` parsing,
  Vulkan devices through the runtime-loaded loader, evdev/SDL3/pad drivers.
- **hearth-secrets**: encrypted file store (ChaCha20-Poly1305, key in a 0600
  file, 0700 dir, refuses a group/world-readable key, fresh nonce per write,
  atomic 0600 writes); keyring backend (feature `keyring`, pure-Rust D-Bus)
  run off-thread with a 5 s timeout; `open_default` picks keyring, else file.
- **hearth-runners**: detects proton-cachyos (`version` file), pkg `wine`,
  `wine-devel`, `wine-proton`, a stray `wine` on PATH, and custom dirs;
  support table per OS/arch from the build prompt §2.
- **`hearth --doctor`**: system, Hearth files (dirs, config, DB, secrets),
  runners (recorded in the DB), FreeBSD stack (ntsync, winesud,
  mac_priority, linprocfs, realtime group, bsd-gamemode), Steam (LSU, Steam
  home, other users' Steam data with migration commands, each library's
  owner and installed count), Vulkan GPUs, controllers.

## Checks run

- `cargo test`: 32 tests pass (core 11, platform 13, secrets 4, runners 3,
  app 1). Platform tests use the real FreeBSD calls (sysctl, modfind, mounts).
- `cargo-clippy clippy --all-targets --all-features -- -D warnings`: clean.
- `cargo run -- --doctor` on this machine: 14 ok, 5 warnings, 0 missing
  (the warnings are real: Steam still owned by `nohearth-games`, one
  library drive not mounted, evdev nodes not readable).

## Deviations from the plan

- `tokio` is not used yet (no async or network in Phase 1); it returns in
  Phase 2 for Steam login.
- Local Steam parsing lives in `hearth-platform::steam_local` for now; it
  moves to `providers/hearth-steam` in Phase 3.
- `rand` dropped: `chacha20poly1305` generates keys and nonces itself (OS RNG).

## FreeBSD caveats found

- The `keyring` crate supports FreeBSD (Secret Service), but nothing answers
  on this desktop, so the encrypted file is used. Installing a Secret Service
  (gnome-keyring or KeePassXC) switches Hearth to it automatically.
- `~/.cargo/bin` holds rustup shims without a default toolchain; they shadow
  pkg's `cargo-clippy`. Run `/usr/local/bin/cargo-clippy clippy ...`, or
  `rustup default stable`, or remove the shims.
- Kernel module names for `modfind` are the names `kldstat -v` lists
  (`elf64`, `ntsync`, `linprocfs`), not `.ko` file names.
- `/dev/input/event*` are not readable by the desktop user by default: a
  devfs rule is needed (Phase 5, `docs/controllers.md`).

## Installing for daily use

    cargo install --locked --path apps/hearth --root ~/.local

puts a release build at `~/.local/bin/hearth` (on PATH here). Re-run after
code changes; `cargo run -- --doctor` uses the debug build instead.
