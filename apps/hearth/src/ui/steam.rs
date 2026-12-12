//! Accounts page: Steam sign-in (Phase 2), now a page of the window.

use super::{App, Message};
use hearth_core::auth::{LoginFlow, LoginInput};
use hearth_core::redact::Redacted;
use hearth_steam::SignedIn;
use iced::futures::SinkExt;
use iced::widget::{button, checkbox, column, container, qr_code, row, scrollable, space, text, text_input};
use iced::{Alignment, Element, Length, Task};
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

pub enum Steam {
    /// Silent re-login with the saved token is running.
    Checking(String),
    SignedOut { account: String, password: String, error: Option<String> },
    Working { step: LoginFlow, code: String, input: UnboundedSender<LoginInput>, qr: Option<qr_code::Data> },
    SignedIn(SignedIn),
}

impl Steam {
    pub fn signed_out(error: Option<String>) -> Self {
        Steam::SignedOut { account: String::new(), password: String::new(), error }
    }
}

#[derive(Debug, Clone)]
pub enum Msg {
    /// Sign in again with the saved token (start-up).
    Resume(String),
    AcceptNotice,
    StartWithHearth(bool),
    Account(String),
    Password(String),
    Code(String),
    SignIn,
    SignInQr,
    SubmitCode,
    Cancel,
    SignOut,
    Flow(LoginFlow),
    Finished(Result<(SignedIn, hearth_core::db::AccountRow), String>),
    SignedOut(Result<hearth_core::db::AccountRow, String>),
}

/// Starts a sign-in on Hearth's async runtime and turns its steps into
/// messages for this window.
fn start(app: &mut App, qr: bool, account: String, password: Redacted<String>) -> Task<Message> {
    let (ev_tx, mut ev_rx) = unbounded_channel();
    let (in_tx, in_rx) = unbounded_channel();
    app.steam = Steam::Working { step: LoginFlow::NeedCredentials, code: String::new(), input: in_tx, qr: None };
    let auth = app.auth.clone();
    let stream = iced::stream::channel(16, async move |mut out: iced::futures::channel::mpsc::Sender<Message>| {
        let work = async {
            if qr { auth.sign_in_qr(ev_tx, in_rx).await } else { auth.sign_in_password(&account, password, ev_tx, in_rx).await }
        };
        tokio::pin!(work);
        loop {
            tokio::select! {
                Some(step) = ev_rx.recv() => { let _ = out.send(Message::Steam(Msg::Flow(step))).await; }
                result = &mut work => {
                    let _ = out.send(Message::Steam(Msg::Finished(result.map_err(|e| e.to_string())))).await;
                    break;
                }
            }
        }
    });
    Task::run(stream, |m| m)
}

pub fn update(app: &mut App, message: Msg) -> Task<Message> {
    match message {
        Msg::Resume(account) => {
            app.steam = Steam::Checking(account.clone());
            let auth = app.auth.clone();
            return Task::perform(async move { auth.sign_in_saved(&account).await.map_err(|e| e.to_string()) }, |r| {
                Message::Steam(Msg::Finished(r))
            });
        }
        Msg::AcceptNotice => {
            app.ctx.config.notices.unofficial_api = true;
            if let Err(e) = app.ctx.save_config() {
                tracing::warn!("saving config: {e}");
            }
        }
        Msg::StartWithHearth(on) => {
            app.ctx.config.steam.start_with_hearth = on;
            if let Err(e) = app.ctx.save_config() {
                tracing::warn!("saving config: {e}");
            }
            if on && let Err(e) = crate::launch::start_steam_silently() {
                tracing::warn!("starting Steam: {e}");
            }
        }
        Msg::Account(v) => {
            if let Steam::SignedOut { account, .. } = &mut app.steam {
                *account = v;
            }
        }
        Msg::Password(v) => {
            if let Steam::SignedOut { password, .. } = &mut app.steam {
                *password = v;
            }
        }
        Msg::Code(v) => {
            if let Steam::Working { code, .. } = &mut app.steam {
                *code = v;
            }
        }
        Msg::SignIn => {
            if let Steam::SignedOut { account, password, .. } = &mut app.steam
                && !account.trim().is_empty()
                && !password.is_empty()
            {
                let account = account.trim().to_owned();
                let password = Redacted(std::mem::take(password));
                return start(app, false, account, password);
            }
        }
        Msg::SignInQr => return start(app, true, String::new(), Redacted(String::new())),
        Msg::SubmitCode => {
            if let Steam::Working { code, input, .. } = &mut app.steam
                && !code.trim().is_empty()
            {
                let _ = input.send(LoginInput::Code(Redacted(std::mem::take(code))));
            }
        }
        Msg::Cancel => {
            if let Steam::Working { input, .. } = &app.steam {
                let _ = input.send(LoginInput::Cancel);
            }
        }
        Msg::Flow(step) => {
            if let Steam::Working { step: current, qr, .. } = &mut app.steam {
                if let LoginFlow::ShowQr { data } = &step {
                    *qr = qr_code::Data::new(data).ok();
                }
                *current = step;
            }
        }
        Msg::Finished(Ok((signed, row))) => {
            if let Err(e) = app.ctx.db.upsert_account(&row) {
                tracing::warn!("recording account: {e}");
            }
            app.steam = Steam::SignedIn(signed);
            return app.maybe_sync();
        }
        Msg::Finished(Err(e)) => {
            let account = match &app.steam {
                Steam::Checking(a) => a.clone(),
                _ => String::new(),
            };
            app.steam = Steam::SignedOut { account, password: String::new(), error: Some(e) };
            // Installed games still show without Steam.
            return app.maybe_sync();
        }
        Msg::SignOut => {
            if let Steam::SignedIn(s) = &app.steam {
                let (auth, account, id) = (app.auth.clone(), s.account.clone(), s.steam_id.to_string());
                return Task::perform(
                    async move {
                        let mut row = auth.sign_out(&account).await.map_err(|e| e.to_string())?;
                        row.account_id = id;
                        Ok(row)
                    },
                    |r| Message::Steam(Msg::SignedOut(r)),
                );
            }
        }
        Msg::SignedOut(result) => {
            let error = match result {
                Ok(row) => app.ctx.db.upsert_account(&row).err().map(|e| e.to_string()),
                Err(e) => Some(e),
            };
            app.steam = Steam::signed_out(error);
        }
    }
    Task::none()
}

pub fn view(app: &App) -> Element<'_, Message> {
    let body: Element<'_, Message> = if !app.ctx.config.notices.unofficial_api { notice() } else { card(&app.steam) };
    let client = container(
        column![
            text("Steam client").size(22),
            checkbox(app.ctx.config.steam.start_with_hearth)
                .label("Start Steam in the background when Hearth opens")
                .on_toggle(|on| Message::Steam(Msg::StartWithHearth(on))),
            text(
                "Steam games with Steam DRM or anti-cheat need the Steam client running; Hearth hands them to it. \
                 With this on, Steam waits in the tray so Play starts the game at once and no Steam window opens."
            )
            .size(13),
        ]
        .spacing(10),
    )
    .padding(20)
    .width(Length::Fill)
    .style(container::rounded_box);
    scrollable(container(column![text("Accounts").size(26), body, super::epic::card(app), super::nexus::card(app), client].spacing(20).max_width(520)).padding(32)).into()
}

/// One-line account state for other pages.
/// The signed-in account name (console top bar).
pub fn account_name(steam: &Steam) -> Option<String> {
    match steam {
        Steam::SignedIn(s) => Some(s.account.clone()),
        _ => None,
    }
}

pub fn summary(steam: &Steam) -> Option<String> {
    match steam {
        Steam::Checking(a) => Some(format!("Signing in to Steam as {a}…")),
        Steam::SignedIn(_) => None,
        Steam::Working { .. } => Some("Steam sign-in in progress (Accounts).".into()),
        Steam::SignedOut { error: Some(e), .. } => Some(format!("Not signed in to Steam: {e}")),
        Steam::SignedOut { .. } => Some("Sign in to Steam on the Accounts page to see your owned games.".into()),
    }
}

fn card(steam: &Steam) -> Element<'_, Message> {
    let m = Message::Steam;
    let title = text("Steam").size(22);
    let content: Element<'_, Message> = match steam {
        Steam::Checking(account) => text(format!("Signing in as {account} with your saved sign-in…")).into(),
        Steam::SignedOut { account, password, error } => {
            let mut col = column![
                text_input("Steam account name", account).on_input(move |v| m(Msg::Account(v))).on_submit(m(Msg::SignIn)),
                text_input("Password", password)
                    .secure(true)
                    .on_input(move |v| m(Msg::Password(v)))
                    .on_submit(m(Msg::SignIn)),
                row![
                    button("Sign in").on_press(m(Msg::SignIn)),
                    button("Sign in with QR code").on_press(m(Msg::SignInQr)).style(button::secondary),
                ]
                .spacing(12),
                text("Hearth keeps only Steam's sign-in token, never your password.").size(13),
            ]
            .spacing(12);
            if let Some(e) = error {
                col = col.push(text(e).style(text::danger));
            }
            col.into()
        }
        Steam::Working { step, code, qr, .. } => match step {
            LoginFlow::NeedCredentials => {
                column![text("Contacting Steam…"), button("Cancel").on_press(m(Msg::Cancel))].spacing(12).into()
            }
            LoginFlow::NeedSteamGuardCode { kind, also_approve } => {
                let mut col = column![
                    text(kind.prompt()),
                    text_input("Steam Guard code", code).on_input(move |v| m(Msg::Code(v))).on_submit(m(Msg::SubmitCode)),
                    row![
                        button("Continue").on_press(m(Msg::SubmitCode)),
                        button("Cancel").on_press(m(Msg::Cancel)).style(button::secondary)
                    ]
                    .spacing(12),
                ]
                .spacing(12);
                if *also_approve {
                    col = col.push(text("Or approve the sign-in in the Steam Mobile app.").size(13));
                }
                col.into()
            }
            LoginFlow::WaitingForMobileApproval => column![
                text("Approve this sign-in in the Steam Mobile app."),
                button("Cancel").on_press(m(Msg::Cancel)).style(button::secondary)
            ]
            .spacing(12)
            .into(),
            LoginFlow::ShowQr { .. } => {
                let mut col = column![text("Scan with the Steam Mobile app (Steam Guard > scan QR code).")]
                    .spacing(12)
                    .align_x(Alignment::Center);
                if let Some(data) = qr {
                    col = col.push(container(qr_code(data).cell_size(5)).padding(12).style(container::bordered_box));
                }
                col.push(button("Cancel").on_press(m(Msg::Cancel)).style(button::secondary)).into()
            }
            LoginFlow::Done { display, .. } => text(display.clone()).into(),
        },
        Steam::SignedIn(s) => column![
            text(format!("Signed in as {}", s.account)).size(18),
            text(format!("SteamID {} · {} games owned", s.steam_id, s.games_owned)).size(14),
            text("Hearth signs you in again on its own next time.").size(13),
            button("Sign out").on_press(m(Msg::SignOut)).style(button::secondary),
        ]
        .spacing(10)
        .into(),
    };
    container(column![title, content].spacing(16)).padding(20).width(Length::Fill).style(container::rounded_box).into()
}

fn notice<'a>() -> Element<'a, Message> {
    container(
        column![
            text("Before you sign in").size(20),
            text(
                "Hearth talks to Steam's servers through an unofficial client library (steam-vent), \
                 the same protocol the Steam client uses. Valve does not support third-party clients; \
                 you use them at your own risk. Hearth never stores your password, never buys anything, \
                 and never bypasses DRM or anti-cheat."
            ),
            button("I understand").on_press(Message::Steam(Msg::AcceptNotice)),
        ]
        .spacing(14)
        .push(space::vertical().height(4)),
    )
    .padding(20)
    .style(container::rounded_box)
    .into()
}
