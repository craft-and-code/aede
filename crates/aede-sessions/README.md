# aede-sessions

Transport-independent, process-local sessions for Aède and Zénodote. Pass a canonical login from `aede_accounts::login_name` to `Attempts::take`. Each minute admits five attempts per name and 100 total, including unknown names. Hosts schedule password work on bounded workers.

Pass a record borrowed directly from the current snapshot to `Sessions::start` under the credential writer lock. If authentication ran on an earlier snapshot, use `Accounts::session_account` to recheck the original epoch and revision first. Detached copies cannot start a session. Use `Sessions::principal` with fresh credentials for each request. Set `touch` only for active requests. Session expiry uses a monotonic clock with 30 minutes idle and 12 hours absolute. Each owner has eight slots with oldest-first replacement. The 256-session server limit never evicts a different owner. Discard all sessions on restart.

Reject duplicate Authorization headers before calling `bearer`. Never log the resulting credential or expose it in an account view. Hosts control authorization, storage and transport.
