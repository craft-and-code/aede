//! Revocable authorization for a single reviewed file operation or batch.
#![forbid(unsafe_code)]
use aede_accounts::{Account, Accounts, LOCAL_OWNER, MAX_PASSWORD_BYTES, Role};

/// Primary identity for rate limiting, independent of login name changes.
pub fn primary(accounts: &Accounts) -> Option<&Account> {
    accounts
        .all()
        .iter()
        .find(|a| a.id == LOCAL_OWNER && a.enabled && a.role == Role::Administrator)
}

/// Keep this value in the worker only. It never contains a password or a verifier.
pub struct Approval {
    epoch: String,
    owner: String,
    actor_revision: u64,
    primary_revision: u64,
}

impl Approval {
    /// The caller has already authenticated the requesting session and limited attempts.
    pub fn verify(accounts: &Accounts, owner: &str, password: Option<&str>) -> Option<Self> {
        let actor = accounts
            .all()
            .iter()
            .find(|a| a.id == owner && a.enabled && a.role == Role::Administrator)?;
        let first = primary(accounts)?;
        if password.is_some_and(|s| s.len() > MAX_PASSWORD_BYTES) {
            return None;
        }
        if owner != LOCAL_OWNER {
            accounts.authenticate(&first.username, password?)?;
        }
        Some(Self {
            epoch: accounts.epoch().to_owned(),
            owner: owner.to_owned(),
            actor_revision: actor.revision(),
            primary_revision: first.revision(),
        })
    }

    /// Check the current generations under the host's session and credential guard.
    pub fn current(&self, accounts: &Accounts, owner: &str) -> bool {
        owner == self.owner
            && [
                (owner, self.actor_revision),
                (LOCAL_OWNER, self.primary_revision),
            ]
            .into_iter()
            .all(|(id, revision)| {
                accounts
                    .session_account(id, &self.epoch, revision)
                    .is_some_and(|a| a.role == Role::Administrator)
            })
    }
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
