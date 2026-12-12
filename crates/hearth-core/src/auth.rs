//! The sign-in state machine every store provider drives and every window
//! renders (build prompt §4). Providers send [`LoginFlow`] steps; the UI
//! answers with [`LoginInput`].

use crate::redact::Redacted;

/// Which Steam Guard (or other store) code the user must type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodeKind {
    /// A code sent by email; `hint` is the address domain Steam reports.
    Email { hint: String },
    /// A code from the store's authenticator app.
    Authenticator,
}

impl CodeKind {
    pub fn prompt(&self) -> String {
        match self {
            CodeKind::Email { hint } if !hint.is_empty() => format!("Enter the code Steam emailed to your address at {hint}"),
            CodeKind::Email { .. } => "Enter the code Steam emailed you".into(),
            CodeKind::Authenticator => "Enter the code from your Steam Mobile app".into(),
        }
    }
}

/// One step of a sign-in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoginFlow {
    NeedCredentials,
    /// Type a code. `also_approve` = approving in the mobile app works too.
    NeedSteamGuardCode { kind: CodeKind, also_approve: bool },
    WaitingForMobileApproval,
    /// Show this text as a QR code (scan with the store's mobile app).
    ShowQr { data: String },
    Done { account: String, display: String },
}

/// What the user gives back.
#[derive(Debug, Clone)]
pub enum LoginInput {
    Credentials { account: String, password: Redacted<String> },
    Code(Redacted<String>),
    Cancel,
}
