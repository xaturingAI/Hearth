//! Accounts page: Epic Games sign-in (Phase 6a).
//!
//! The user presses "Sign in with Epic Games", their browser opens Epic's
//! own page with a code already filled in, they sign in and confirm, and
//! Hearth notices by itself (it asks Epic every few seconds), checks the
//! sign-in with Epic and loads the library. Fallback: the code way.

use super::{App, Message};
use crate::epic;
use hearth_core::db::AccountRow;
use hearth_core::models::AuthState;
use hearth_epic::DeviceLogin;
use iced::widget::{button, checkbox, column, container, row, text, text_input};
use iced::{Element, Length, Task};

pub enum Epic {
    SignedOut { error: Option<String> },
    /// Asking Epic for a sign-in code.
    Starting,
    /// The browser page is open; Hearth waits for the confirmation.
    Waiting { login: DeviceLogin, handle: iced::task::Handle },
    /// The code way: paste what Epic shows.
    Code { text: String, error: Option<String>, busy: bool },
    SignedIn { name: String },
    /// The saved sign-in no longer works.
    Expired { name: String },
}

impl Epic {
    /// The state the database knows about (no network).
    pub fn from_db(db: &hearth_core::Database) -> Self {
        match epic::account(db) {
            Some(a) if a.state == AuthState::SignedIn => Epic::SignedIn { name: a.display_name.unwrap_or_default() },
            Some(a) if a.state == AuthState::Expired => Epic::Expired { name: a.display_name.unwrap_or_default() },
            _ => Epic::SignedOut { error: None },
        }
    }
}

#[derive(Debug, Clone)]
pub enum Msg {
    AcceptNotice,
    SignIn,
    Started(Result<DeviceLogin, String>),
    OpenAgain,
    CopyLink,
    Cancel,
    Finished(Result<AccountRow, String>),
    UseCode,
    OpenCodePage,
    CodeText(String),
    SubmitCode,
    SignOut,
    SignedOut(Result<(), String>),
}

fn open(url: &str) -> Option<String> {
    crate::nexus::open_url(url).err().map(|e| format!("could not open the browser: {e}"))
}

pub fn update(app: &mut App, message: Msg) -> Task<Message> {
    let m = Message::Epic;
    match message {
        Msg::AcceptNotice => {
            app.ctx.config.notices.epic_api = true;
            if let Err(e) = app.ctx.save_config() {
                tracing::warn!("saving config: {e}");
            }
        }
        Msg::SignIn => {
            app.epic = Epic::Starting;
            return Task::perform(
                async {
                    let c = epic::client().map_err(|e| e.to_string())?;
                    c.start_device_login().await.map_err(|e| e.to_string())
                },
                move |r| m(Msg::Started(r)),
            );
        }
        Msg::Started(Err(e)) => app.epic = Epic::SignedOut { error: Some(e) },
        Msg::Started(Ok(login)) => {
            // The click on "Sign in with Epic Games" (which names the
            // browser) is the user's OK to open it.
            if std::env::var_os("HEARTH_SCREENSHOT").is_none()
                && let Some(e) = open(&login.verification_uri_complete)
            {
                tracing::warn!("{e}");
            }
            let secrets = app.ctx.secrets.clone();
            let l = login.clone();
            let (task, handle) = Task::perform(
                async move {
                    let c = epic::client().map_err(|e| e.to_string())?;
                    let s = c.wait_for_device_login(&l, || false).await.map_err(|e| e.to_string())?;
                    // Hearth's own check: Epic confirms this session is valid
                    // and belongs to the account that just signed in.
                    c.verify(&s).await.map_err(|e| format!("Epic did not confirm the sign-in: {e}"))?;
                    epic::signed_in(&secrets, s).await.map_err(|e| e.to_string())
                },
                move |r| m(Msg::Finished(r)),
            )
            .abortable();
            app.epic = Epic::Waiting { login, handle };
            return task;
        }
        Msg::OpenAgain => {
            if let Epic::Waiting { login, .. } = &app.epic
                && let Some(e) = open(&login.verification_uri_complete)
            {
                tracing::warn!("{e}");
            }
        }
        Msg::CopyLink => {
            if let Epic::Waiting { login, .. } = &app.epic {
                return iced::clipboard::write(login.verification_uri_complete.clone());
            }
        }
        Msg::Cancel => {
            if let Epic::Waiting { handle, .. } = &app.epic {
                handle.abort();
            }
            app.epic = Epic::SignedOut { error: None };
        }
        Msg::Finished(Ok(row)) => {
            if let Err(e) = app.ctx.db.upsert_account(&row) {
                tracing::warn!("recording the Epic account: {e}");
            }
            app.epic = Epic::SignedIn { name: row.display_name.unwrap_or_default() };
            return app.start_sync();
        }
        Msg::Finished(Err(e)) => {
            app.epic = match &app.epic {
                Epic::Code { text, .. } => Epic::Code { text: text.clone(), error: Some(e), busy: false },
                _ => Epic::SignedOut { error: Some(e) },
            }
        }
        Msg::UseCode => {
            if let Epic::Waiting { handle, .. } = &app.epic {
                handle.abort();
            }
            app.epic = Epic::Code { text: String::new(), error: None, busy: false };
        }
        Msg::OpenCodePage => {
            if let Some(e) = open(&hearth_epic::code_login_url())
                && let Epic::Code { error, .. } = &mut app.epic
            {
                *error = Some(e);
            }
        }
        Msg::CodeText(v) => {
            if let Epic::Code { text, error, .. } = &mut app.epic {
                *text = v;
                *error = None;
            }
        }
        Msg::SubmitCode => {
            if let Epic::Code { text, error, busy } = &mut app.epic {
                let code = match hearth_epic::parse_auth_code(text) {
                    Ok(c) => c,
                    Err(e) => {
                        *error = Some(e.to_string());
                        return Task::none();
                    }
                };
                *busy = true;
                let secrets = app.ctx.secrets.clone();
                return Task::perform(
                    async move {
                        let c = epic::client().map_err(|e| e.to_string())?;
                        let s = c.sign_in_with_code(&code).await.map_err(|e| e.to_string())?;
                        c.verify(&s).await.map_err(|e| format!("Epic did not confirm the sign-in: {e}"))?;
                        epic::signed_in(&secrets, s).await.map_err(|e| e.to_string())
                    },
                    move |r| m(Msg::Finished(r)),
                );
            }
        }
        Msg::SignOut => {
            let secrets = app.ctx.secrets.clone();
            return Task::perform(async move { epic::sign_out(&secrets).await.map_err(|e| e.to_string()) }, move |r| m(Msg::SignedOut(r)));
        }
        Msg::SignedOut(r) => {
            if let Some(a) = epic::account(&app.ctx.db)
                && let Err(e) = app.ctx.db.upsert_account(&AccountRow { state: AuthState::SignedOut, ..a })
            {
                tracing::warn!("recording Epic sign-out: {e}");
            }
            app.epic = Epic::SignedOut { error: r.err() };
        }
    }
    Task::none()
}

/// After a sync: the sign-in may have ended on Epic's side.
pub fn after_sync(app: &mut App) {
    if matches!(app.epic, Epic::SignedIn { .. }) {
        app.epic = Epic::from_db(&app.ctx.db);
    }
}

pub fn card(app: &App) -> Element<'_, Message> {
    let m = Message::Epic;
    let browser = app.nexus.browser_name();
    let games = app.games.iter().filter(|g| g.provider == hearth_core::models::ProviderId::Epic && g.owned).count();
    let title = text("Epic Games").size(22);
    let content: Element<'_, Message> = if !app.ctx.config.notices.epic_api {
        column![
            text(
                "Hearth talks to the Epic Games Store through the same unofficial interface the Epic Games \
                 Launcher, Legendary and Heroic use. Epic does not support third-party launchers; you use \
                 them at your own risk. Hearth keeps only Epic's sign-in token, never your password, never \
                 buys anything and never bypasses DRM or anti-cheat."
            )
            .size(14),
            button("I understand").on_press(m(Msg::AcceptNotice)),
        ]
        .spacing(12)
        .into()
    } else {
        match &app.epic {
            Epic::SignedOut { error } => {
                let mut col = column![
                    text("Sign in to see your Epic games in Hearth's library."),
                    button("Sign in with Epic Games").on_press(m(Msg::SignIn)),
                    text(format!("Opens epicgames.com in {browser}. Sign in there and press Confirm; Hearth notices by itself.")).size(13),
                    button("Use a code instead").on_press(m(Msg::UseCode)).style(button::text),
                ]
                .spacing(12);
                if let Some(e) = error {
                    col = col.push(text(e.clone()).style(text::danger));
                }
                col.into()
            }
            Epic::Starting => text("Asking Epic for a sign-in code…").into(),
            Epic::Waiting { login, .. } => column![
                text(format!("Finish signing in in {browser}.")).size(18),
                text("Sign in on Epic's page and press Confirm. The page should show this code:").size(14),
                container(text(login.user_code.clone()).size(28)).padding([6, 14]).style(container::bordered_box),
                text("Waiting for Epic… Hearth checks every few seconds; the code works for 10 minutes.").size(13),
                row![
                    button("Open the page again").on_press(m(Msg::OpenAgain)).style(button::secondary),
                    button("Copy link").on_press(m(Msg::CopyLink)).style(button::secondary),
                    button("Cancel").on_press(m(Msg::Cancel)).style(button::secondary),
                ]
                .spacing(12),
                button("Use a code instead").on_press(m(Msg::UseCode)).style(button::text),
            ]
            .spacing(12)
            .into(),
            Epic::Code { text: t, error, busy } => {
                let mut col = column![
                    text("1. Open Epic's sign-in page and sign in."),
                    button(text(format!("Open sign-in page in {browser}"))).on_press(m(Msg::OpenCodePage)).style(button::secondary),
                    text("2. Epic then shows a short page of text. Copy all of it and paste it here."),
                    text_input("Paste the page (or just the authorizationCode)", t).on_input(move |v| m(Msg::CodeText(v))).on_submit(m(Msg::SubmitCode)),
                    row![
                        if *busy { button("Signing in…") } else { button("Sign in").on_press(m(Msg::SubmitCode)) },
                        button("Back").on_press(m(Msg::Cancel)).style(button::secondary),
                    ]
                    .spacing(12),
                ]
                .spacing(12);
                if let Some(e) = error {
                    col = col.push(text(e.clone()).style(text::danger));
                }
                col.into()
            }
            Epic::SignedIn { name } => column![
                text(format!("Signed in as {name}")).size(18),
                text(if app.sync.is_some() && games == 0 { "Loading your Epic games…".to_owned() } else { format!("{games} Epic games in your library") }).size(14),
                text("Hearth signs you in again on its own next time.").size(13),
                checkbox(app.ctx.config.library.show_unreal_engine)
                    .label("Show Unreal Engine content and Fab assets in the library")
                    .on_toggle(|on| Message::Lib(super::library::Msg::ShowUnreal(on))),
                text("Plugins, Blueprints, sample projects and asset packs. They need a game engine, which does not run on FreeBSD, so they are hidden by default.").size(13),
                button("Sign out").on_press(m(Msg::SignOut)).style(button::secondary),
            ]
            .spacing(10)
            .into(),
            Epic::Expired { name } => column![
                text(format!("The Epic sign-in for {name} has ended.")),
                button("Sign in again").on_press(m(Msg::SignIn)),
                button("Use a code instead").on_press(m(Msg::UseCode)).style(button::text),
            ]
            .spacing(12)
            .into(),
        }
    };
    container(column![title, content].spacing(16)).padding(20).width(Length::Fill).style(container::rounded_box).into()
}

/// The signed-in Epic account name (console Settings).
pub fn account_name(epic: &Epic) -> Option<String> {
    match epic {
        Epic::SignedIn { name } => Some(name.clone()),
        _ => None,
    }
}
