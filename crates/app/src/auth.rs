//! Settings-facing desktop auth state.
//!
//! The protocol rules live in `classping_sync::auth` (ported from web
//! `lib/desktop-auth.ts`). This module only turns them into friendly UI state.

use classping_sync::auth::{Credential, PendingSignIn, SessionToken};

pub const SECRET_KEY: &str = "clerk-session";

#[derive(Debug, Default)]
pub struct State {
    pub credential: Option<Credential>,
    /// Short-lived and memory-only. The OS vault holds the rotating credential,
    /// which can mint another one after restart.
    pub token: Option<SessionToken>,
    pub pending: PendingSignIn,
    pub return_url: String,
    pub waiting: bool,
    pub busy: bool,
    /// A newly signed-in account cannot see or upload anonymous planner rows
    /// until the student makes the C-8 adoption choice.
    pub needs_adoption: bool,
    pub error: String,
}

impl State {
    pub fn account_title(&self) -> String {
        let Some(credential) = &self.credential else {
            return "Not signed in".into();
        };
        if !credential.account.display_name.is_empty() {
            credential.account.display_name.clone()
        } else if !credential.account.email.is_empty() {
            credential.account.email.clone()
        } else {
            "Signed in".into()
        }
    }

    pub fn account_detail(&self) -> String {
        let Some(credential) = &self.credential else {
            return "Sign in, or create a free account, in your browser to sync this device.".into();
        };
        if !credential.account.email.is_empty() && credential.account.email != self.account_title() {
            credential.account.email.clone()
        } else {
            "Your session is kept in this computer's secure credential vault.".into()
        }
    }

    pub fn action_label(&self) -> &'static str {
        if self.busy {
            "Signing in…"
        } else if self.waiting {
            "Open sign-in page again"
        } else {
            "Sign in or create account"
        }
    }
}

pub fn clerk_config() -> Result<classping_sync::auth::Config, String> {
    let key = std::env::var("CLASSPING_CLERK_PUBLISHABLE_KEY")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .or_else(|| option_env!("CLASSPING_CLERK_PUBLISHABLE_KEY").map(str::to_owned))
        .ok_or_else(|| "Sign-in isn't configured in this build yet.".to_string())?;
    classping_sync::auth::Config::from_publishable_key(&key).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use classping_sync::auth::Account;

    #[test]
    fn account_copy_is_clear_signed_out_and_signed_in() {
        let mut state = State::default();
        assert_eq!(state.account_title(), "Not signed in");
        assert!(state.account_detail().contains("sync"));
        state.credential = Some(Credential {
            device_token: "token".into(),
            client_id: "client".into(),
            session_id: "session".into(),
            account: Account {
                user_id: "user".into(),
                email: "ada@example.com".into(),
                display_name: "Ada Student".into(),
            },
        });
        assert_eq!(state.account_title(), "Ada Student");
        assert_eq!(state.account_detail(), "ada@example.com");
    }
}
