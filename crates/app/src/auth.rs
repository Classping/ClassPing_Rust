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
    /// Clerk refused to refresh the saved session. The credential and the
    /// account's planner stay; sync waits until the student signs in again.
    pub expired: bool,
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
        if self.expired {
            return "Your sign-in ended, so changes can't reach the cloud. They're saved on this device and sync after you sign in again.".into();
        }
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
        } else if self.expired {
            "Sign in again"
        } else {
            "Sign in or create account"
        }
    }
}

/// Whether a finished sign-in is the same account signing back in, with
/// its planner already open. Then there is nothing to adopt: the account's
/// cache, and the changes waiting in it, carry on syncing. Any other sign-in
/// (a first one, another account, or one still choosing) asks first.
pub fn resumes_open_account(before: &State, signed_in_user: &str) -> bool {
    !before.needs_adoption
        && before
            .credential
            .as_ref()
            .is_some_and(|credential| credential.account.user_id == signed_in_user)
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
        assert_eq!(state.action_label(), "Sign in or create account");

        state.expired = true;
        assert!(state.account_detail().contains("sign in again"));
        assert!(state.account_detail().contains("saved on this device"));
        assert_eq!(state.action_label(), "Sign in again");
        state.waiting = true;
        assert_eq!(state.action_label(), "Open sign-in page again");
    }

    fn signed_in(user: &str) -> State {
        State {
            credential: Some(Credential {
                device_token: "token".into(),
                client_id: "client".into(),
                session_id: "session".into(),
                account: Account {
                    user_id: user.into(),
                    email: String::new(),
                    display_name: String::new(),
                },
            }),
            ..State::default()
        }
    }

    #[test]
    fn signing_back_in_as_the_same_account_skips_the_adoption_question() {
        let mut before = signed_in("user_a");
        before.expired = true;
        assert!(resumes_open_account(&before, "user_a"));
    }

    #[test]
    fn any_other_sign_in_still_asks_first() {
        assert!(!resumes_open_account(&State::default(), "user_a"));
        assert!(!resumes_open_account(&signed_in("user_b"), "user_a"));
        let mut choosing = signed_in("user_a");
        choosing.needs_adoption = true;
        assert!(!resumes_open_account(&choosing, "user_a"));
    }
}
