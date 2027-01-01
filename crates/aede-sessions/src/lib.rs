//! Process-local bearer sessions. Hosts control storage, locking and transport.
//! Load current credentials for every check and hold the installation writer
//! lock when starting a session or authorizing a mutation.
#![forbid(unsafe_code)]
use aede_accounts::{Account, Accounts, Role, random_token};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

pub const ABSOLUTE_LIFETIME: Duration = Duration::from_secs(12 * 60 * 60);
pub const IDLE_LIFETIME: Duration = Duration::from_secs(30 * 60);
pub const RATE_WINDOW: Duration = Duration::from_secs(60);
pub const MAX_SESSIONS: usize = 256;
pub const MAX_ACCOUNT_SESSIONS: usize = 8;

#[derive(Clone, PartialEq, Eq)]
pub struct Principal {
    pub owner: String,
    pub username: String,
    pub role: Role,
    epoch: String,
    revision: u64,
    token: String,
}

impl Principal {
    /// Opaque credential, never include it in a log or an account view.
    pub fn token(&self) -> &str {
        &self.token
    }
}

#[derive(Clone, PartialEq, Eq)]
struct Session {
    principal: Principal,
    created: Instant,
    last_seen: Instant,
}

impl Session {
    fn live(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.created) < ABSOLUTE_LIFETIME
            && now.saturating_duration_since(self.last_seen) < IDLE_LIFETIME
    }

    fn superseded_by(&self, accounts: &Accounts) -> bool {
        // An asynchronously loaded snapshot may precede this login. Only a
        // strictly newer revision in the same epoch proves it is obsolete.
        self.principal.epoch == accounts.epoch()
            && accounts.all().iter().any(|account| {
                account.id == self.principal.owner && account.revision() > self.principal.revision
            })
    }
}

#[derive(Default)]
pub struct Attempts {
    global: Option<(Instant, usize)>,
    names: BTreeMap<String, (Instant, usize)>,
}

impl Attempts {
    pub fn take(&mut self, name: &str, now: Instant) -> Result<(), Limited> {
        let name = name.to_ascii_lowercase();
        self.names
            .retain(|_, (started, _)| now.saturating_duration_since(*started) < RATE_WINDOW);
        let global = self.global.get_or_insert((now, 0));
        if now.saturating_duration_since(global.0) >= RATE_WINDOW {
            *global = (now, 0);
        }
        if global.1 >= 100 || self.names.get(&name).is_some_and(|(_, count)| *count >= 5) {
            return Err(Limited);
        }
        global.1 += 1;
        self.names.entry(name).or_insert((now, 0)).1 += 1;
        Ok(())
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Limited;

#[derive(Debug, PartialEq, Eq)]
pub enum StartError {
    Randomness,
    Capacity,
    StaleAccount,
}

/// Parse one authorization header. Callers must reject duplicate headers.
pub fn bearer(first: &str, token_bytes: usize) -> Option<&str> {
    let (scheme, credentials) = first.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("Bearer") {
        return None;
    }
    // Only surplus SP belong to the separator: legacy secrets can themselves
    // contain spaces, so preserve the exact configured number of token bytes.
    let padding = credentials.len().checked_sub(token_bytes)?;
    let token = credentials.get(padding..)?;
    (!token.is_empty() && credentials.as_bytes()[..padding].iter().all(|b| *b == b' '))
        .then_some(token)
}

pub fn token_matches(left: &str, right: &str) -> bool {
    if left.len() != 64 || right.len() != 64 {
        return false;
    }
    left.bytes()
        .zip(right.bytes())
        .fold(0_u8, |different, (a, b)| different | (a ^ b))
        == 0
}

#[derive(Default, Clone, PartialEq, Eq)]
pub struct Sessions(Vec<Session>);

impl Sessions {
    pub fn count(&self) -> usize {
        self.0.len()
    }

    /// Check the current generation. Passive checks never refresh idle time.
    pub fn principal(
        &mut self,
        accounts: &Accounts,
        token: &str,
        touch: bool,
        now: Instant,
    ) -> Option<Principal> {
        let sessions = &mut self.0;
        sessions.retain(|session| session.live(now) && !session.superseded_by(accounts));
        let index = sessions
            .iter()
            .position(|session| token_matches(&session.principal.token, token))?;
        let session = &mut sessions[index];
        let account = accounts.session_account(
            &session.principal.owner,
            &session.principal.epoch,
            session.principal.revision,
        )?;
        if touch {
            session.last_seen = session.last_seen.max(now);
        }
        let mut principal = session.principal.clone();
        principal.username = account.username.clone();
        principal.role = account.role;
        Some(principal)
    }

    /// Start a session under the writer lock. Borrow the record directly from
    /// this snapshot. After a reload, recheck the authenticated epoch and
    /// revision via `Accounts::session_account` before passing its result here.
    pub fn start(
        &mut self,
        accounts: &Accounts,
        account: &Account,
        now: Instant,
    ) -> Result<Principal, StartError> {
        // The local owner ID and revision can match across installations,
        // and epoch rotation need not change any field in the record.
        if !account.enabled
            || !accounts
                .all()
                .iter()
                .any(|entry| std::ptr::eq(entry, account))
        {
            return Err(StartError::StaleAccount);
        }
        let token = random_token().map_err(|_| StartError::Randomness)?;
        let sessions = &mut self.0;
        sessions.retain(|session| {
            session.live(now)
                && accounts
                    .session_account(
                        &session.principal.owner,
                        &session.principal.epoch,
                        session.principal.revision,
                    )
                    .is_some()
        });
        if sessions
            .iter()
            .filter(|session| session.principal.owner == account.id)
            .count()
            >= MAX_ACCOUNT_SESSIONS
            && let Some(index) = sessions
                .iter()
                .position(|session| session.principal.owner == account.id)
        {
            sessions.remove(index);
        }
        if sessions.len() >= MAX_SESSIONS {
            return Err(StartError::Capacity);
        }
        let principal = Principal {
            owner: account.id.clone(),
            username: account.username.clone(),
            role: account.role,
            epoch: accounts.epoch().into(),
            revision: account.revision(),
            token,
        };
        sessions.push(Session {
            principal: principal.clone(),
            created: now,
            last_seen: now,
        });

        Ok(principal)
    }

    pub fn end(&mut self, captured: &Principal) {
        self.0
            .retain(|session| !token_matches(session.principal.token(), captured.token()));
    }
}

#[cfg(test)]
#[path = "sessions_tests.rs"]
mod tests;
