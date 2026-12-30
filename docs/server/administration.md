# Enable local administration

On local HTTP, administration can scan/fetch and manage accounts. An [account administrator](accounts.md) may use their session. The transitional personal routes address `local` and accept only an administrator session owning `local` or the trusted installation token; other administrators use `/api/me/v1` for their own personal data. The optional legacy administrative token also works for installation work; without accounts or a token, administration is disabled. [HTTPS](remote.md) permits these operations only with a current administrator account session; the legacy token stays local to HTTP.

## Configure the token before startup

Choose a private random ASCII secret of at least 32 characters, put it in `AEDE_ADMIN_TOKEN` in the server's environment, then start Aède. Use a protected service-manager secret when running a service. For a temporary terminal session, you can enter the secret without displaying it or placing its literal value in shell history:

```sh
read -r -s AEDE_ADMIN_TOKEN
export AEDE_ADMIN_TOKEN
aede serve
```

Type the secret and press Enter when `read` waits. This example assumes bash/zsh and a private terminal environment. Without accounts, an absent token leaves administration unavailable (404); an invalid configured token prevents startup. Setting the variable only in a client does not change the running server: restart with its environment configured.

In another trusted local client terminal, set the same environment variable securely. Each administrative request sends **one** header:

```sh
curl 'http://127.0.0.1:8787/api/admin/v1/collections' \
  -H "Authorization: Bearer $AEDE_ADMIN_TOKEN"
```

The value is expanded locally. Never place it in a URL, website JavaScript, repository or log. The legacy token refuses every Origin header, even a matching localhost origin; account sessions follow the shared local-origin check. No browser login/cookie interface exists. Foreign Host/Origin checks can reject a request before authentication.

## Request-body rules

For JSON, send `Content-Type: application/json` and an object, not an array/string. Supported field names use `snake_case`; unknown fields and wrong types give `400 invalid_body`. Bodies are limited to 16 KiB (64 KiB for the explicit [album decode check](jobs.md#post-apiadminv1check) with completed-file paths) and must finish within one second (`408 request_timeout` on timeout). Valid JSON with invalid combinations/ranges gives `400 invalid_parameters`. Bodyless operations must not contain a JSON object. In particular, **no scan body** and **`{}` scan body** intentionally select different modes.

Reads use no body. Task routes accept no query parameters; personal routes only accept their documented selectors/pagination. GET personal/task routes also support HEAD with the same authentication and validation and no response body.

Document, report and image uploads, maintenance confirmations and nonempty session-revocation bodies also require an object with named fields. Positional arrays are refused before changing stores, assets or credentials. These routes retain their documented size limits, deadlines and specific error codes; larger upload envelopes do not relax the object requirement. Bodyless legacy session revocation remains supported.

Nested records documented as objects also require named fields: maintenance filters, relation/video changes, radio snapshots, file-tag changes, physical-copy details, parental days/windows, service keys and drawing settings. Positional arrays are refused before writes or job admission. Lists of records remain arrays of objects; drawing RGB colors remain numeric arrays. Optional fields retain their documented omitted/null behavior.

## Errors and permissions

`401 unauthorized` means a missing/incorrect/duplicate Bearer header, or an Origin with the legacy token. A `user` or `auditor` account receives `403 forbidden`. Without accounts or a token, administration returns `404 not_found`. Jobs use the server's OS permissions: scan/fetch paths belong to that host and require a trusted administrator.

The server reads music and tags without changing them. Images, lyrics and analysis sidecars are derivatives that may require destination write access. Service keys default to the server environment; authenticated administrative fetch jobs may use bounded client-owned keys for that job only, without changing the installation configuration (see [fetch jobs](jobs.md)). Administrative personal routes retain `local`; `/api/me/v1` uses the session's owner. Requests cannot choose a different owner.

Continue with [Scan/fetch jobs and cancellation](jobs.md) or [Personal-data routes](personal.md). The [operating guide](../operating.md) covers long-running service permissions and backups.

## Import a FlacCompagnon report

`POST /api/admin/v1/analysis/import` accepts `{"report":"<JSON document>"}` from an administrator. It retains measurements in Aède without copying a sidecar by default. The report text is limited to 16 MiB, the JSON envelope to twice that plus 1 KiB, and the upload timeout is 20 seconds. The result reports `matched`, `moved`, `waiting`, `stale` and `older` counts.

With `analysis_import_archive_v1`, an optional `archive_for` release reference explicitly requests a sidecar copy for the album shown by the client. Every uploaded file must resolve unambiguously to a current catalogued file, including the selected album. A one-album document is copied into that album folder; several albums require one album artist and a shared parent artist folder below a watched root. Paths come from the catalogue, never the uploaded report's `root`. Readable reports in the relevant artist, album or disc folders prevent another copy when they cover all the uploaded current files. Stale, failed and truncated records do not count as coverage. Existing ordinary files and links are never overwritten. Ambiguous scope gives `400 analysis_archive_scope`; an unavailable or occupied output gives `409 analysis_archive_failed` before publishing imported conclusions.

The response adds `archived: true` when a copy was made, `false` when a report was already present, and `null` for an ordinary import. Copies use `FlacCompagnon-import.json` or a numbered name when a partial report already occupies that name. They preserve the original document bytes and need no hard-link support. Uploads have no original report-file timestamp: the copy retains an undated fallback (Unix epoch modification time), so its new creation cannot promote an older result on a subsequent scan. Explicit per-entry measurement dates remain authoritative. A process interruption during exclusive creation may leave an incomplete report, which parsing refuses; no filesystem snapshot or cross-file transaction is claimed. See [imported analyses](../imported-analyses.md).

An individually excluded report does not count towards coverage. An excluded archive filename is skipped in favour of an available numbered name. Uploads preserve existing integrity verdicts and fingerprints, including evidence for earlier file revisions. Aède prepares the updated conclusions before copying the report to the music folder, so a failed preparation leaves no new archive. The prepared conclusions are published after the requested copy succeeds.

With `analysis_import_status_v1`, administrators can use `GET /api/admin/v1/analysis/import?ref=<release>` to inspect `report_present` before enabling the import action. This read checks for successful current coverage of every selected album file in the same artist, album and disc folders. Missing or excluded neighbouring folders are skipped. The read performs no import and adds no path beyond the album reference. Missing capability is unknown availability, not proof that the library contains no report.

If the selected album or its volume is missing from a watched location, the request succeeds with `folder_available: false` and `report_present: false`. Disable album import until the folder is available again and refresh the album to check again. Older servers may omit `folder_available`. A value of `true` does not guarantee write access. Archival always rechecks the destination. Excluded and out-of-scope albums and other I/O errors still fail.


M3U generation accepts optional `m3u_scope: "album" | "artist" | "both"` when `steps` includes `m3u`. Absence retains album-only publication; other stages cannot accept this field. The advertised `generation_m3u_scope` capability allows clients to offer the choice before starting. Destinations are folders of the selected server library, never client Downloads. Unselected existing M3Us are retained.
