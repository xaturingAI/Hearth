//! `hearth`: the launcher binary.
//!
//!   hearth                  open the window (Phase 2: Accounts / Steam sign-in)
//!   hearth --doctor         check this machine
//!   hearth steam status     saved Steam sign-in and its expiry
//!   hearth steam relogin    sign in again with the saved token (no password)
//!   hearth steam logout     remove the saved Steam tokens
//!   hearth --mini           the small list window
//!   hearth --console        the fullscreen console shell
//!   hearth library sync     refresh owned games, installs and artwork
//!   hearth library list     print the library ([--installed])
//!   hearth launch <game>    start a game (appid, title) and wait for it

mod context;
mod doctor;
mod epic;
mod epic_cli;
mod epic_install;
mod launch;
mod library_cli;
mod library_sync;
mod loaders;
mod me3;
mod loot;
mod mods;
mod nexus;
mod nexus_cli;
mod mods_cli;
mod steam_cli;
mod session;
mod steamlink;
mod steam_install;
mod runners_cli;
mod tricks;
mod tricks_cli;
mod ui;

use clap::{Parser, Subcommand};

#[derive(Debug, Parser)]
#[command(name = "hearth", version, about = "BSD-first game launcher")]
struct Cli {
    /// Check this machine: OS, runners, our FreeBSD gaming stack, Steam,
    /// GPU and controllers. Changes nothing except creating Hearth's own
    /// config/data directories and database.
    #[arg(long)]
    doctor: bool,

    /// Open the small list window instead of the full one.
    #[arg(long)]
    mini: bool,

    /// Open the fullscreen console shell (controller/keyboard).
    #[arg(long, conflicts_with = "mini")]
    console: bool,

    /// Handle a Nexus Mods "Mod Manager Download" link (nxm://...); the
    /// browser runs this once Hearth is the nxm handler.
    #[arg(long, value_name = "LINK")]
    nxm: Option<String>,

    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Steam account commands (sign in from the window).
    Steam {
        #[command(subcommand)]
        action: SteamAction,
    },
    /// Epic Games account: sign in from the browser, status, sign out.
    Epic {
        #[command(subcommand)]
        action: EpicAction,
    },
    /// Hearth as a login-screen session (console mode in gamescope).
    Session {
        #[command(subcommand)]
        action: SessionAction,
    },
    /// Start a game or app and wait until it exits (records playtime).
    Launch {
        /// Steam appid, local id, or (part of) the title.
        game: String,
        /// Test: `hearth` = start a Steam game with Hearth's own steamclient
        /// (docs/steam-client-plan.md milestone 1).
        #[arg(long, hide = true)]
        steamclient: Option<String>,
    },
    /// Wine tools for a game's prefix: winetricks verbs, winecfg, regedit,
    /// running an installer (Steam games: like protontricks).
    Tricks {
        /// Steam appid, local id, or (part of) the title.
        game: String,
        #[command(subcommand)]
        action: TricksAction,
    },
    /// Nexus Mods account, link handler, search and downloads.
    Nexus {
        #[command(subcommand)]
        action: NexusAction,
    },
    /// Mods of a game: install archives, turn them on/off (deployed with
    /// links; `vanilla` removes every file Hearth placed).
    Mods {
        /// Steam appid, local id, or (part of) the title.
        game: String,
        #[command(subcommand)]
        action: ModsAction,
    },
    /// Wine/Proton runners: installed ones and FreeBSD builds to download.
    Runners {
        #[command(subcommand)]
        action: RunnersAction,
    },
    /// Library commands.
    Library {
        #[command(subcommand)]
        action: LibraryAction,
    },
}

#[derive(Debug, Subcommand)]
enum EpicAction {
    /// Who is signed in (checked with Epic) and how many games.
    Status,
    /// Sign in on epicgames.com in your browser; Hearth notices by itself.
    Login {
        /// Only print the link, do not open the browser.
        #[arg(long)]
        no_browser: bool,
    },
    /// Sign in with the code Epic shows (fallback): without an argument,
    /// prints the page to open.
    Code { pasted: Option<String> },
    /// Sign out and forget the saved sign-in.
    Logout,
    /// Load the owned Epic library into Hearth.
    Sync,
    /// Install an Epic game (title or app name) into a folder.
    Install {
        game: String,
        /// Parent folder (a game folder is made inside); default from the
        /// config, else ~/Games/Epic.
        #[arg(long)]
        to: Option<std::path::PathBuf>,
    },
    /// Update an installed Epic game to the latest build.
    Update { game: String },
    /// Check every file of an installed Epic game; repair what is wrong.
    Verify { game: String },
    /// Use a copy already on disk (Heroic, Legendary, the Epic launcher):
    /// checks every file, downloads what is wrong, records the install.
    Link { game: String, folder: std::path::PathBuf },
    /// Delete an Epic game's files (its Wine prefix with saves is kept).
    Uninstall { game: String },
    /// Debug: print Epic's catalog entry for an app name (JSON).
    #[command(hide = true)]
    Catalog { app_name: String },
    /// Debug: download and summarize a game's current build manifest.
    #[command(hide = true)]
    Manifest {
        app_name: String,
        /// Compare this folder with the manifest (file sizes).
        #[arg(long)]
        dir: Option<std::path::PathBuf>,
    },
}

#[derive(Debug, Subcommand)]
enum NexusAction {
    /// Browser, link handler, account.
    Status,
    /// Sign in with your personal API key (stored in Hearth's secret store).
    Login { key: String },
    Logout,
    /// Make Hearth handle the website's "Mod Manager Download" buttons.
    RegisterHandler,
    /// Search a game's mods on Nexus (most endorsed first).
    Search { game: String, words: Vec<String> },
    /// Files of a mod.
    Files { game: String, mod_id: u64 },
    /// Download and install a file (Premium; free accounts get the page).
    Download { game: String, mod_id: u64, file_id: u64 },
}

#[derive(Debug, Subcommand)]
enum ModsAction {
    List,
    /// Unpack a .zip/.7z/.rar as a new mod (off until enabled).
    Install { archive: std::path::PathBuf },
    Enable { id: String },
    Disable { id: String },
    /// Remove a mod: its files leave the game and its unpacked copy is deleted.
    Remove { id: String },
    /// Turn every mod off and restore the game's own files.
    Vanilla,
    /// Sort the plugin load order (Hearth's LOOT-style sort with LOOT's
    /// community masterlist) and show its messages.
    Sort {
        /// Use only plugin data and your own rules (no masterlist download).
        #[arg(long)]
        offline: bool,
        /// Put back the load order from before the last sort.
        #[arg(long)]
        undo: bool,
        /// Write the sorted order (without it, the result is only shown,
        /// as LOOT does before "Apply").
        #[arg(long)]
        apply: bool,
        /// Download the masterlist now, even if it is less than a day old.
        #[arg(long)]
        update: bool,
    },
    /// Where the sort gets its community masterlist: show it, or set a web
    /// address (https://...), a file on this computer, or `default`
    /// (LOOT's own).
    MasterlistSource { source: Option<String> },
    /// The game's script extender (SKSE64, F4SE, SFSE...): `status`, `on`
    /// / `off` (Play starts it instead of the game), `check` (the official
    /// page's current build), `pick` (which Nexus file fits your game),
    /// `get` (download and install it), `unhook` (remove Hearth from
    /// Steam's launch options).
    Loader {
        #[arg(default_value = "status")]
        what: String,
    },
    /// me3, the mod loader for Dark Souls III, Sekiro, Elden Ring, Armored
    /// Core VI and Nightreign: `status`, `install` (latest release), `on` /
    /// `off` (Play starts me3 with your enabled mods), `profile` (show it).
    Me3 {
        #[arg(default_value = "status")]
        what: String,
    },
}

#[derive(Debug, Subcommand)]
enum RunnersAction {
    /// Installed runners and the builds the configured sources offer.
    List,
    /// Download (if needed) and unpack a runner, e.g. proton-cachyos-11.0.20261015_1.
    Install { name: String },
}

#[derive(Debug, Subcommand)]
enum TricksAction {
    /// Show the prefix, the Wine build and what winetricks installed.
    Info,
    /// List winetricks verbs (optionally only those matching a word).
    Verbs { search: Option<String> },
    /// Install winetricks verbs (e.g. vcrun2022 corefonts).
    Install {
        #[arg(required = true)]
        verbs: Vec<String>,
    },
    /// Wine settings (winecfg).
    Winecfg,
    /// Registry editor.
    Regedit,
    /// Control panel.
    Control,
    /// Run a Windows program or installer in this prefix.
    Run { program: std::path::PathBuf },
    /// Stop every Wine program of this prefix.
    Kill,
}

#[derive(Debug, Subcommand)]
enum LibraryAction {
    /// Refresh owned Steam games, installed games on every drive, and artwork.
    Sync,
    /// Re-read the installed games on every Steam drive (no network).
    Rescan,
    /// Add a program, script, Windows .exe or URL to the library.
    Add {
        title: String,
        target: String,
        /// Arguments passed to it.
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// Print the library.
    List {
        /// Only installed games.
        #[arg(long)]
        installed: bool,
    },
}

#[derive(Debug, Subcommand)]
enum SessionAction {
    /// Run the session (what the login screen starts).
    Run,
    /// Print the login-screen entry; install it as root, e.g.
    /// `hearth session desktop-file | sudo tee /usr/local/share/wayland-sessions/hearth.desktop`.
    DesktopFile,
    /// List the desktops "Switch to desktop" can start.
    Desktops,
    /// Write the session's files (Hyprland config, start script) into DIR
    /// and print what the login session would start, without starting it.
    Preview {
        #[arg(long, default_value = "hearth-session-preview")]
        dir: std::path::PathBuf,
    },
}

#[derive(Debug, Subcommand)]
enum SteamAction {
    /// Show the saved Steam account and how long its sign-in stays valid.
    Status,
    /// Sign in again with the saved token, without a password.
    Relogin,
    /// Sign out: remove the saved refresh token and Steam Guard data.
    Logout,
    /// Ask Steam whether this account owns an app (live ticket, no client).
    Owns {
        /// Steam appid.
        appid: u32,
    },
    /// Install or update a game without the Steam client.
    Install {
        /// Steam appid or (part of) the title.
        game: String,
        /// Steam library folder to install into (default: most free space).
        #[arg(long)]
        library: Option<std::path::PathBuf>,
    },
    /// Check an installed game's files and re-download what differs.
    Verify {
        game: String,
    },
    /// Debug: tell Steam this account plays an app; print what Steam shows.
    #[command(hide = true)]
    Playing { appid: u32 },
    /// Debug: fetch a game's stats from Steam and check Hearth reads them.
    #[command(hide = true)]
    Stats { appid: u32 },
}

fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    // The login session logs to its own file (SDDM's log is overwritten at
    // the next login); everything it starts writes there too.
    let session_log = matches!(cli.command, Some(Command::Session { action: SessionAction::Run })).then(session::open_log).flatten();
    let filter = || {
        tracing_subscriber::EnvFilter::try_from_env("HEARTH_LOG").unwrap_or_else(|_| {
            tracing_subscriber::EnvFilter::new(if session_log.is_some() { "warn,hearth::session=info" } else { "warn" })
        })
    };
    match session_log.as_ref().and_then(|f| f.try_clone().ok()) {
        Some(f) => tracing_subscriber::fmt().with_env_filter(filter()).with_ansi(false).with_writer(std::sync::Mutex::new(f)).init(),
        // In the session stderr is the session log: no colour codes in it.
        None => tracing_subscriber::fmt().with_env_filter(filter()).with_ansi(!session::in_session()).with_writer(std::io::stderr).init(),
    }

    if cli.doctor {
        let report = doctor::run()?;
        print!("{}", report.render());
        return Ok(());
    }
    if let Some(link) = &cli.nxm {
        return nexus_cli::handle_link(link);
    }
    match cli.command {
        Some(Command::Session { action }) => match action {
            SessionAction::Run => session::run(session_log.as_ref()),
            SessionAction::DesktopFile => {
                print!("{}", session::desktop_file(&std::env::current_exe()?));
                Ok(())
            }
            SessionAction::Desktops => {
                for d in session::desktops() {
                    println!("{:<12} {}{}", d.id, d.name, if d.switchable() { "" } else { " (X11: from the login screen only)" });
                }
                Ok(())
            }
            SessionAction::Preview { dir } => {
                let setup = session::setup(std::path::absolute(&dir)?)?;
                session::write_session_files(&setup)?;
                println!("files      {}", setup.dir.display());
                println!("screens    {:?}, main screen {}", setup.screens, if setup.main_screen.is_empty() { "automatic" } else { &setup.main_screen });
                println!("GPU order  {}", setup.drm_devices.as_deref().unwrap_or("compositor's choice"));
                for (i, w) in session::wrappers(&setup, session::on_path).iter().enumerate() {
                    let env: Vec<String> = w.env.iter().map(|(k, v)| format!("{k}={v}")).collect();
                    println!("{}. {:<10} {} {}", i + 1, w.name, env.join(" "), w.argv.join(" "));
                }
                Ok(())
            }
        },
        Some(Command::Steam { action }) => {
            let ctx = context::Context::open()?;
            match action {
                SteamAction::Status => steam_cli::status(&ctx),
                SteamAction::Relogin => steam_cli::relogin(&ctx),
                SteamAction::Logout => steam_cli::logout(&ctx),
                SteamAction::Owns { appid } => steam_cli::owns(&ctx, appid),
                SteamAction::Install { game, library } => steam_cli::install(&ctx, &game, library),
                SteamAction::Verify { game } => steam_cli::install(&ctx, &game, None),
                SteamAction::Playing { appid } => steam_cli::playing(&ctx, appid),
                SteamAction::Stats { appid } => steam_cli::stats(&ctx, appid),
            }
        }
        Some(Command::Epic { action }) => {
            let mut ctx = context::Context::open()?;
            match action {
                EpicAction::Status => epic_cli::status(&ctx),
                EpicAction::Login { no_browser } => epic_cli::login(&mut ctx, !no_browser),
                EpicAction::Code { pasted } => epic_cli::code(&mut ctx, pasted),
                EpicAction::Logout => epic_cli::logout(&ctx),
                EpicAction::Sync => epic_cli::sync_cmd(&mut ctx),
                EpicAction::Install { game, to } => {
                    let root = to.unwrap_or_else(|| epic_install::default_root(&ctx.config));
                    epic_cli::job(&mut ctx, &game, |_| epic_install::Mode::Install { root })
                }
                EpicAction::Update { game } => epic_cli::job(&mut ctx, &game, |_| epic_install::Mode::Update),
                EpicAction::Verify { game } => epic_cli::job(&mut ctx, &game, |_| epic_install::Mode::Verify),
                EpicAction::Link { game, folder } => {
                    let dir = std::fs::canonicalize(&folder)?;
                    epic_cli::job(&mut ctx, &game, |_| epic_install::Mode::Link { dir })
                }
                EpicAction::Uninstall { game } => epic_cli::uninstall(&mut ctx, &game),
                EpicAction::Catalog { app_name } => epic_cli::catalog(&ctx, &app_name),
                EpicAction::Manifest { app_name, dir } => epic_cli::manifest(&ctx, &app_name, dir.as_deref()),
            }
        }
        Some(Command::Launch { game, steamclient }) => {
            let mut ctx = context::Context::open()?;
            library_cli::launch(&mut ctx, &game, steamclient.as_deref() == Some("hearth"))
        }
        Some(Command::Tricks { game, action }) => {
            use hearth_runners::tricks::Tool;
            let mut ctx = context::Context::open()?;
            let job = match action {
                TricksAction::Info => return tricks_cli::info(&mut ctx, &game),
                TricksAction::Verbs { search } => return tricks_cli::verbs(&mut ctx, &game, search.as_deref()),
                TricksAction::Install { verbs } => tricks::Job::Install(verbs),
                TricksAction::Winecfg => tricks::Job::Tool(Tool::Winecfg),
                TricksAction::Regedit => tricks::Job::Tool(Tool::Regedit),
                TricksAction::Control => tricks::Job::Tool(Tool::Control),
                TricksAction::Run { program } => tricks::Job::Tool(Tool::Run(std::fs::canonicalize(program)?)),
                TricksAction::Kill => tricks::Job::Tool(Tool::Kill),
            };
            tricks_cli::run(&mut ctx, &game, job)
        }
        Some(Command::Nexus { action }) => {
            let mut ctx = context::Context::open()?;
            match action {
                NexusAction::Status => nexus_cli::status(&ctx),
                NexusAction::Login { key } => nexus_cli::login(&ctx, &key),
                NexusAction::Logout => {
                    nexus::forget_key(&ctx.secrets)?;
                    println!("Signed out of Nexus Mods.");
                    Ok(())
                }
                NexusAction::RegisterHandler => {
                    nexus::register_handler()?;
                    println!("Hearth now handles Nexus \"Mod Manager Download\" links.");
                    Ok(())
                }
                NexusAction::Search { game, words } => nexus_cli::search(&mut ctx, &game, &words),
                NexusAction::Files { game, mod_id } => nexus_cli::files(&mut ctx, &game, mod_id),
                NexusAction::Download { game, mod_id, file_id } => nexus_cli::download(&mut ctx, &game, mod_id, file_id),
            }
        }
        Some(Command::Mods { game, action }) => {
            let mut ctx = context::Context::open()?;
            match action {
                ModsAction::List => mods_cli::list(&mut ctx, &game),
                ModsAction::Install { archive } => mods_cli::install(&mut ctx, &game, &archive),
                ModsAction::Enable { id } => mods_cli::enable(&mut ctx, &game, &id, true),
                ModsAction::Disable { id } => mods_cli::enable(&mut ctx, &game, &id, false),
                ModsAction::Remove { id } => mods_cli::remove(&mut ctx, &game, &id),
                ModsAction::Vanilla => mods_cli::vanilla(&mut ctx, &game),
                ModsAction::Sort { offline, undo, apply, update } => mods_cli::sort(&mut ctx, &game, offline, undo, apply, update),
                ModsAction::MasterlistSource { source } => mods_cli::masterlist_source(&mut ctx, &game, source),
                ModsAction::Loader { what } => mods_cli::loader(&mut ctx, &game, &what),
                ModsAction::Me3 { what } => mods_cli::me3(&mut ctx, &game, &what),
            }
        }
        Some(Command::Runners { action }) => {
            let mut ctx = context::Context::open()?;
            match action {
                RunnersAction::List => runners_cli::list(&mut ctx),
                RunnersAction::Install { name } => runners_cli::install(&mut ctx, &name),
            }
        }
        Some(Command::Library { action }) => {
            let ctx = context::Context::open()?;
            match action {
                LibraryAction::Sync => library_cli::sync(&ctx),
                LibraryAction::Rescan => {
                    let changed = library_sync::refresh_installs(&ctx.paths, &ctx.config)?;
                    println!("{}", if changed { "Installed games updated." } else { "No changes." });
                    Ok(())
                }
                LibraryAction::Add { title, target, args } => {
                    let mut ctx = ctx;
                    library_cli::add(&mut ctx, &title, &target, &args)
                }
                LibraryAction::List { installed } => library_cli::list(&ctx, installed),
            }
        }
        None => {
            // Started from the desktop menu there is no terminal to read a
            // panic in: say why Hearth cannot open, as a notification.
            if let Err(e) = context::Context::open() {
                let msg = format!("{e:#}");
                let _ = std::process::Command::new("notify-send")
                    .args(["--app-name=Hearth", "--icon=dialog-error", "Hearth could not start", &msg])
                    .stdin(std::process::Stdio::null())
                    .status();
                anyhow::bail!("Hearth could not start: {msg}");
            }
            let r = ui::run(if cli.console {
                ui::Mode::Console
            } else if cli.mini {
                ui::Mode::Mini
            } else {
                ui::Mode::Desktop
            });
            if session::in_session() {
                // The login session waits for this process: end it now that
                // the window is gone, instead of waiting for background work
                // (seen: 8 s of black screen with a cursor after Log out).
                tracing::warn!("session: Hearth's window closed; exiting ({})", if r.is_ok() { "ok" } else { "error" });
                if let Err(e) = &r {
                    tracing::error!("{e:#}");
                }
                std::process::exit(i32::from(r.is_err()));
            }
            r
        }
    }
}
