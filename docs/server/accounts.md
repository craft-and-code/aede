# Accounts, sessions and private data

Persistent [OpenSubsonic keys](subsonic.md) are managed by the local CLI and authenticate only `/rest`; native routes continue to require bearer sessions. Account generation changes, including either account-wide session-revocation route, also remove that account's keys. Restoring a backup containing accounts removes all restored keys and rotates the epoch; a legacy backup without accounts preserves current credentials and keys. Ordinary sign-out revokes only its session.

Initialize accounts with [accounts](../cli/accounts.md). With no account store on first access in a fresh local HTTP process, catalog reads remain anonymous and local administration uses the optional `AEDE_ADMIN_TOKEN`. Once the process has observed the store, every `/api/v1` HTTP or WebSocket request needs an account session or, on local HTTP, the administrative token. A missing store then fails closed until that process stops; restarting local HTTP without the store restores anonymous compatibility mode. Unreadable or exposed credentials fail closed even on first access. [HTTPS](remote.md) always requires accounts and accepts only sessions; administrative routes require a named administrator session there.

An `admin` may manage accounts and installation work. A `user` may read and change only their own personal data. An `auditor` can read the shared catalog and use `GET` or `HEAD` only on their own `/api/me/v1` data; every personal mutation, password change, administration or job route returns `403 forbidden`. Auditors may still sign in, inspect their session and sign out.

See [parental controls](parental.md) for administrator-owned artist visibility, schedules, shared audio budgets and the `parental_enabled` session field.

## Sign in and manage a session

Login names contain 1–64 ASCII letters, digits, dots, underscores or hyphens, including at least one letter or digit. They compare case-insensitively.

| Method and path | Body | Result |
| --- | --- | --- |
| `POST /api/auth/v1/session` | `{"username":"alice","password":"…"}` | 200 `{token,token_type:"Bearer",expires_at,account}` |
| `GET /api/auth/v1/session` | None | 200 account metadata |
| `DELETE /api/auth/v1/session` | None | 204; revoke this session |
| `PUT /api/auth/v1/password` | `{"current_password":"…","new_password":"…"}` | 204; revoke all sessions for this account (`auditor`: 403) |

`expires_at` is the absolute expiry in Unix seconds. Send exactly one `Authorization: Bearer <token>` header on subsequent requests. Query tokens, cookies and the administrative token cannot authenticate `/api/auth/v1` or `/api/me/v1`. Never put secrets in URLs, command arguments, logs or browser local storage. A protected JSON file can provide the login body with `curl --data-binary @/private/path/login.json`; secure its output because it contains the session token. This API targets explicit local clients; there is no browser login screen or cookie session yet.

The Bearer scheme ignores ASCII case and accepts one or more ASCII spaces before the token. Protected-resource `401 unauthorized` responses include `WWW-Authenticate: Bearer realm="aede"`. The JSON `POST /api/auth/v1/session` exchange and `401 invalid_credentials` password errors do not carry that Bearer challenge.

Session tokens contain 256 bits from the OS random generator and stay in process memory. They expire after 12 hours or 30 minutes without an authenticated client request. Server notifications do not refresh inactivity. Logout, restart, credential/role/name/status changes and revocation invalidate sessions; credential restore rotates the store epoch. WebSockets recheck before sending and every second, then close invalid sessions. There are at most 256 sessions overall and eight per account; opening a ninth replaces that account's oldest session. Overall capacity returns `429 session_limit`.

Login/password verification uses two bounded workers. Limits are five attempts per login name and 100 overall per minute, including successful attempts; `429 login_limited` includes `Retry-After: 60`. Unknown names, disabled accounts and wrong passwords return the same `401 invalid_credentials`. Busy authentication returns `503 authentication_busy`; unreadable credentials return `503 accounts_unavailable`. Requests use the existing 16 KiB body limit and one-second body timeout, require JSON objects and reject unknown fields/query parameters. Responses carry `Cache-Control: no-store`.

Account-store reads use a separate budget of eight concurrent workers. HTTP requests, including playback WebSocket handshakes, wait up to two seconds for admission during short bursts (for example album-cover loading), then return `503 authentication_busy` if no slot becomes available. This bounds the wait for a worker, not filesystem I/O after admission. Cancellation removes a queued request, server shutdown takes priority over admission, and the current credentials are loaded after the wait so revocation remains effective.

Clients can explicitly time a short sequential series of `GET /api/auth/v1/session` calls to observe authenticated application response times. This small `no-store` account response does not acquire the catalogue lock or decode audio. Clients must retain the captured session, validate its account identity, bound dispatch and stop on cancellation or owner replacement. Timings include transport, authentication and server processing; they are neither a bandwidth benchmark nor packet-loss measurements. Normal credential revocation and account admission still apply.

## Own annotations, history and collections

Use the [personal routes](personal.md) with `/api/me/v1` replacing `/api/admin/v1`. Their selectors, bodies, pagination and response shapes are unchanged. The server derives the owner from the session; no request can choose it. This includes history counts and collection contents. A `user` or `admin` can use every listed method for that owner. An `auditor` can use only `GET` and `HEAD`; mutations return `403 forbidden`. Two blocking workers shared with catalog lists/entity details, navigation and inspection bound personal operations; worker saturation returns `503 personal_busy`, and writer-lock contention returns `409 store_busy`. Every personal operation uses the current disk catalog and user store under the writer lock, then rechecks the session before exposing or changing data.

| Route | Methods |
| --- | --- |
| `/api/me/v1/annotation` | GET/HEAD/PUT by `ref` |
| `/api/me/v1/history` | GET/HEAD paginated events; POST a listen |
| `/api/me/v1/collection` | GET/HEAD/PUT/PATCH/DELETE by `name` |
| `/api/me/v1/collections` | GET/HEAD paginated collections |
| `/api/me/v1/playback` | GET WebSocket upgrade; [audio contract](playback.md), user/admin only |

The transitional `/api/admin/v1/{annotation,history,collection,collections}` routes address `local` only. They accept the trusted installation administrative token or an administrator session whose owner is `local` (the first administrator). A different administrator receives `403 forbidden` on these personal routes and must use `/api/me/v1` for their own data. Their account and installation-job administration remains available. The CLI remains trusted as the OS owner and continues its existing local scope.

## Account administration

On local HTTP, administrators can run [installation jobs](jobs.md) and manage accounts; a `user` or `auditor` receives `403 forbidden` on administration. HTTPS requires a named administrator session for these routes; legacy tokens remain unavailable. An enabled administrator must always remain. Use an administrator session or the optional legacy administrative token:

| Method and path | Body | Result |
| --- | --- | --- |
| `GET /api/admin/v1/accounts` | None | 200 array of account metadata |
| `POST /api/admin/v1/accounts` | `{username,password,role}`; `role` is `admin`, `user` or `auditor` | 201 new account metadata |
| `GET /api/admin/v1/accounts/{username}` | None | 200 account metadata |
| `PATCH /api/admin/v1/accounts/{username}` | At least one of `username,role,enabled,password`, optional `expected_owner` | 200 updated metadata; relevant sessions revoked |
| `DELETE /api/admin/v1/accounts/{username}` | `{expected_owner}` matching the stable account ID | 204 removes credentials and client keys, preserving private documents |
| `DELETE /api/admin/v1/accounts/{username}/sessions` | Optional `{expected_owner}` matching the stable account ID | 204; revoke all sessions for that account |

`account_deletion_v1` advertises explicit account deletion. A mismatched owner returns 409, and the administrator must use another account to delete their own login. The last enabled administrator and administrators still supervising accounts are protected. The supervising administrator retains exclusive control over a locked target. Removing credentials invalidates existing access and leaves annotations, history, collections and other private originals under the original owner. A later account with the same login receives a new owner and cannot inherit those documents.

Administrative clients should retain the selected stable account ID and send it as `expected_owner` for ordinary PATCH edits as well. `account_revocation_v1` advertises the same confirmation on session revocation: a mismatched owner returns 409 before changing credentials, sessions or client keys. A nonempty revocation body must contain only a string `expected_owner`; legacy bodyless callers remain supported. Phémios requires this capability before sending an owner-confirmed revocation instead of falling back to the mutable login name.

`account_promotion_v1` advertises confirmed promotion with all parental restrictions cleared. After explicit user confirmation, a named administrator sends PATCH `{expected_owner,role:"admin",clear_parental:true,expected_parental_revision}` using the owner and revision from the target's parental GET. A different owner or stale policy revision returns 409. The responsible supervisor's exclusive lock remains enforced; an unnamed installation token cannot use this operation. Role and reset are committed in one account-store replacement, revoking the target's sessions and client keys while retaining its identity, password and private data. All hidden references/menus, schedules, budgets and radio/podcast rules are cleared. Later demotion does not restore these old rules. A plain role PATCH continues to refuse promotion of a supervised account; the reset flag and policy revision are accepted only together with an owner-confirmed `admin` role.

Metadata fields are `id,username,role,enabled,created_at,updated_at`. They contain no verifier, session generation or secret. PATCH rejects null, unknown fields and invalid changes without partial publication. Invalid account operations return `400 account_refused`; missing accounts return `404 account_not_found`. Initial setup/recovery stays with the local CLI; no public registration or email recovery is implemented. See [the account design](../design/accounts.md) for protected storage and backup compatibility.
