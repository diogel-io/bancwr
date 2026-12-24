# Bancwr

The Bancwr bunker: a self-hosted Nostr signer that holds an nsec and signs on request,
over HTTP and over NIP-46.

`bunker` is the crate name and the vocabulary used throughout the API and the environment
variables. Bancwr is the product.

## Running
The project supports loading environment variables from a `.env` file in the project root.
The server runs on port 3000 by default, but this can be changed using the `BUNKER_PORT` environment variable.

### The key, encrypted at rest (#94)

The bunker never runs from a plain key. Its key is in a file encrypted with XChaCha20-Poly1305
under a root credential, 64 hex characters in the file `BANCWR_ROOT_KEY_FILE` names. Create them
once:

```bash
mkdir -p -m 700 secrets data
export BANCWR_ROOT_KEY_FILE=secrets/bancwr_root_key BANCWR_BACKUP_KEY_FILE=secrets/bancwr_backup_key
cargo run -- init
```

`init` creates the root credential, the backup passphrase and the key where they are missing, checks
the ones that exist, and prints the npub. It never replaces a file. It refuses to run when the key
file exists without its root credential, or a database without its key file. The key is generated and
written only as ciphertext. With `--import` it reads an existing key, as an nsec or in hex, from
standard input instead. `--admin <npub>` checks the first administrator's key. `--uid <uid>` hands
the files and their directories to the containers' user. [`setup.sh`](../docs/installing.md) runs it
for a hosted installation, and `./setup.sh dev` for local development.

`import-key` encrypts a key from a file instead, for a bunker set up by hand:

```bash
(umask 077; ${EDITOR:-nano} secrets/bunker_nsec)   # the key, as an nsec or in hex
BUNKER_NSEC_FILE=secrets/bunker_nsec cargo run -- import-key
rm secrets/bunker_nsec
```

`import-key` writes `bunker-key.enc` beside the database (`BANCWR_KEY_PATH` sets another path),
prints the npub, and never replaces an existing key file. It reads `BUNKER_NSEC_FILE` first, then
`BUNKER_NSEC`. Then run the bunker with neither set:

```bash
BANCWR_ROOT_KEY_FILE=secrets/bancwr_root_key BUNKER_PORT=4000 cargo run
```

While `BUNKER_NSEC` or `BUNKER_NSEC_FILE` is set, or the root credential is missing or wrong, or the
key file is missing or altered, the bunker runs locked: it signs nothing, NIP-46 does not start,
`/health` answers `503` with `{"status":"locked","reason":"..."}`, `bunker healthcheck` prints the
reason, and `GET /api/bunker/status` reports the `signer` check failed with it. Only the status and
the member lookup that sign-in needs answer; every other route answers `503`. Under compose, see
[docs/operating.md](../docs/operating.md#protecting-the-bunker-key), which also covers migrating a
0.1.0 bunker and backing up and restoring the bunker.

`bunker backup` writes an encrypted archive of a consistent database snapshot and the key file to
standard output, safe while the bunker runs. `bunker restore` reads one from standard input into an
empty data directory, revoking every NIP-46 connection and unused token before the database is put
there (#95). Both read the
backup passphrase, 16 characters or more and not the root credential, from the file
`BANCWR_BACKUP_KEY_FILE` names, and the root credential from `BANCWR_ROOT_KEY_FILE`: an archive is
encrypted under the passphrase and authenticated under the root credential. `restore` checks that
the root credential decrypts the archived key and verifies the archive, and that its database holds
only tables and indexes, before writing anything:

```bash
(umask 077; openssl rand -base64 24 > secrets/bancwr_backup_key)
BANCWR_BACKUP_KEY_FILE=secrets/bancwr_backup_key BANCWR_ROOT_KEY_FILE=secrets/bancwr_root_key \
  cargo run -- backup > bancwr.bcwr
BANCWR_BACKUP_KEY_FILE=secrets/bancwr_backup_key BANCWR_ROOT_KEY_FILE=secrets/bancwr_root_key \
  DATABASE_PATH=restored/bancwr.db cargo run -- restore < bancwr.bcwr
```

### From SQLite (logging & configuration):
By default, the bunker uses SQLite to store the signing log, audit events (#96) and configuration.
SQLite is compiled into the binary via `rusqlite` with the `bundled` feature, so no
system SQLite installation is required.

The database file is created at `./data/bancwr.db` by default.
You can change the path using the `DATABASE_PATH` environment variable.

```bash
DATABASE_PATH=./custom_path/bunker.db cargo run
```

The runtime database and its WAL sidecar files (`-wal`, `-shm`) are excluded from
version control. Do not commit database files; use explicit seed fixtures instead.

## API

### Authentication and roles

This boundary, and the others Bancwr relies on, are described in the
[threat model](../docs/threat-model.md) (B3, T6).

The browser never calls the bunker: it calls the frontend's Nitro server, which proxies
`/api/bunker/*` and attaches the caller's identity. When `BANCWR_PROXY_SECRET` is set, every
`/api/bunker/*` request must carry:

| Header | Value |
|--------|-------|
| `x-bancwr-identity` | the signed-in user's pubkey, lowercase hex, or `service` (the frontend acting for itself during sign-in) |
| `x-bancwr-timestamp` | Unix time, within 30 s of the bunker's clock and not before the bunker process started (401 `stale` otherwise) |
| `x-bancwr-nonce` | 32 lowercase hex characters, new for every request |
| `x-bancwr-signature` | lowercase hex HMAC-SHA256 of `v2\n<timestamp>\n<nonce>\n<METHOD>\n<path?query>\n<identity>\n<body-sha256>` under `BANCWR_PROXY_SECRET`, where `<body-sha256>` is the lowercase hex SHA-256 of the body's exact bytes (of nothing, for no body) |

The frontend holds the same secret as `NUXT_PROXY_SECRET`. The bunker accepts each nonce once, so a
signed request cannot be sent again, or with another body; a reused nonce is 401 with reason
`replayed`, and a body over 2 MiB is 413. The bunker then looks the pubkey up in the vault on every
request.

#### Access by role (#77)

The roles are `administrator` and `signer` (shown as Admin and Signer, #143). Administrator is a
superset; both hold NIP-46 connections. The
matrix lives in one place, `Access` in `src/proxy_auth.rs`, and `src/server.rs` puts each route in
its group:

| Route | administrator | signer | `service` |
|-------|:---:|:---:|:---:|
| `GET /health` | open | open | open |
| `GET /api/bunker/status` | yes | yes | yes |
| `GET /api/bunker/logs`, `/metrics`, `/config` | yes | | |
| `GET /api/bunker/logs/export`; `GET`, `PUT /api/bunker/logs/retention` | yes | | |
| `GET /api/bunker/logs/mine` | own | own | |
| `GET /api/bunker/team` | yes | a lead | |
| `POST /api/bunker/team` | yes | a lead: signers into their departments | |
| `DELETE`, `PATCH /api/bunker/team/:id` | yes | | |
| `GET /api/bunker/team/by-pubkey/:pubkey` | yes | | yes |
| `POST /api/bunker/auth/challenge`, `/proof` (#151) | | | yes |
| `POST /api/bunker/auth/logout` (#151) | own session | own session | |
| `GET`, `PUT /api/bunker/relays` | yes | | |
| `POST`, `GET /api/bunker/connections/tokens`; `DELETE /api/bunker/connections/tokens/:id` | all but on another member's own key (#138) | own, and a lead's department's | |
| `POST /api/bunker/connections/own-tokens` (#138) | on their own key | on their own key | |
| `GET /api/bunker/connections` | all but on another member's own key (#138) | own, and a lead's department's | |
| `DELETE /api/bunker/connections/:id` | any but on another member's own key (#138) | own, and a lead's department's | |
| `POST /api/bunker/connections/nostrconnect/preview`, `POST /api/bunker/connections/nostrconnect` | for any member | for themselves; a lead for their department's members | |
| `GET /api/bunker/approvals` | all but on another member's own key (#138) | own, and a lead's department's | |
| `POST /api/bunker/approvals/:id/approve`, `/reject` | yes, but not on another member's own key (#138) | a lead: their department's | |
| `GET /api/bunker/identities` | all, with members and leads | those they may use; a lead's with members and leads | |
| `POST /api/bunker/identities` | yes | a lead, who leads the new one | |
| `PATCH`, `DELETE /api/bunker/identities/:pubkey` | yes | a lead: their department's (renaming, retiring; never the mark) | |
| `PUT`, `DELETE /api/bunker/identities/:pubkey/members/:member` | yes | a lead: their department's members, or themselves | |
| `POST /api/bunker/identities/:pubkey/sign` | yes | a lead: their department's | |

Refusals: `401 {"error":"not_authenticated","reason":…}` without a valid signature;
`403 {"error":"not_registered","npub":…}` for a key not in the vault; `403 {"error":"forbidden"}`
for a role the route does not allow.

**Departments (#147).** "A lead" is a signer holding a `lead` grant on an identity (see "More than
one identity"). The routes marked for a lead are in the guard's signer group, and each handler
allows an administrator, or a lead of the department of the identity the request names, read from
the database on every request with `Database::may_lead`. A signer who leads nothing gets
`403 {"error":"forbidden"}` from them, as from the administrator group. A lead is refused another
department's identity with `403 {"error":"forbidden"}`, another department's token, connection or
held request with 404, as if it did not exist, and a registration outside their departments, or of
anything but a signer, with `403 {"error":"not_your_department"}`. Only administrators appoint or
remove a lead, mark an identity administrator only, remove members from the bunker, change roles,
or read logs, metrics, relays and configuration.

**A member's own key (#138).** An identity with an `owner` is that member's alone, whatever the
table says for administrators and leads. Only its owner issues on it, through
`POST /api/bunker/connections/own-tokens` or a `nostrconnect://` code for themselves, lists and
decides its held requests, and retires it with `DELETE /api/bunker/identities/:pubkey`. Anyone
else gets `403 {"error":"owned_identity"}` on the identity routes and from
`POST /api/bunker/connections/tokens`, and `403 {"error":"not_your_identity"}` on another
member's key. Its held requests, tokens and connections are left out of their lists, and deciding
or revoking one is a 404, as for one that doesn't exist. Nobody renames it, grants it or signs with it from the console.

`BANCWR_PROXY_SECRET` is required: the bunker does not start without it (#11). It may instead be
read from the file `BANCWR_PROXY_SECRET_FILE` names, trimmed, at least 32 characters; setting both
is refused (#151). The bunker has no CORS headers: browsers never call it directly.

#### Member proof (#151)

With `BANCWR_MEMBER_PROOF=required` the console's signature no longer says alone who is calling: a
member identity is accepted only with a bunker session started from that member's own sign-in, sent
as `x-bancwr-member-session`. Without one, or with one started for another pubkey, the request is
`401 {"error":"not_authenticated","reason":"member_proof_required"}`. The `service` identity needs
none. `required` is the default, and needs `BANCWR_CONSOLE_URL`; the bunker refuses to start without
it. `off` is only for an older console run apart from the bunker during an upgrade: the routes below
then answer `404 {"error":"member_proof_off"}` and the signature decides alone, as before 0.2.0.

1. `POST /api/bunker/auth/challenge`, as `service`: `{"challenge": "<112 hex>"}`, for 300 s. The
   bunker stores nothing for it: the challenge carries its expiry and a MAC under a key the bunker
   makes when it starts, so any number can be asked for. A restart makes every earlier one unknown.
2. The member signs their NIP-98 sign-in (kind 27235) as for the console, with the bunker's
   challenge in the body's `proofs` array, so the event's `payload` tag covers it.
3. `POST /api/bunker/auth/proof`, as `service`, with `{"authorization": "Nostr <base64 event>",
   "body": "<the exact body signed>"}`. The bunker checks the event as the console does, with
   `BANCWR_CONSOLE_URL` + `/api/auth/login` as its `u`, and needs a live challenge of its own in
   `proofs` (the first 64 are read). It uses the first live one, and refuses a body that holds
   any challenge of its own that has started a session already. A sign-in that starts a session
   uses that one challenge up, so a sign-in starts one session at most; one that is refused uses
   none up. Sent again unchanged it is refused again, unless what refused it has changed
   meanwhile: a key registered in the team inside the event's 120 s, for instance, can then be
   given its session. The signed event is marked used as well, so the same sign-in is refused
   whichever of its challenges it would use next. The bunker remembers a used challenge for at
   least 60 s past its expiry, and a used event as long past the 120 s it is accepted, at most
   10,000 of them; past that, 429 `too_many_sign_ins`. It answers `{"session", "expires_at",
   "pubkey", "role"}`; 401 with the reason (`malformed_authorization`, `wrong_kind`, `bad_signature`,
   `stale_event`, `wrong_url`, `wrong_method`, `payload_mismatch`, `expired_challenge`,
   `unknown_challenge`); 403 `{"error":"forbidden","reason":"bunker_key"}` for one of the bunker's
   own identities; 403 `not_registered` for a key not in its team.
4. `POST /api/bunker/auth/logout`, as the member with their session, ends it: `{"ended": true}`.

A session lasts 12 hours. The bunker keeps only its SHA-256, in the database, so a restart keeps it;
each member keeps at most 20, the oldest ended first, and a restore ends them all. The routes are on
the locked router too, so an administrator can still sign in and read why a bunker is locked.

The examples below leave the three headers out for brevity; every `/api/bunker/*` request needs
them.

### Health Check
`GET /health`
Returns `{"status": "ok"}` when the server is running. Used for health checks. Never authenticated.

### Bunker Status
`GET /api/bunker/status`
Returns the bunker's health, public key and version. It answers 200 whatever the health: it is a
report, not a probe. Container probes use `/health`, which touches nothing, so a flapping relay
never restarts the container.

`status` is `healthy`, `degraded` or `unhealthy`, from four checks in `checks`:

| Check | `pass` | `warn` | `fail` |
|-------|--------|--------|--------|
| `signer` | signs and verifies a throwaway event, never published | | it cannot |
| `database` | the audit log's table answers | | it does not |
| `relays` | every NIP-46 relay is connected and none has stopped delivering (one not confirmed yet still passes) | some are, not all | none is, or NIP-46 is on with no relays |
| `administrator` | an administrator is registered | none is, so nobody can manage the bunker (set `BANCWR_ADMIN_PUBKEY`) | the team could not be read |

Any `fail` makes the bunker `unhealthy`; otherwise any `warn` makes it `degraded`. No relay
connected is a failure because NIP-46 is the bunker's only signing path. With NIP-46 off, the
relay check is `disabled` and does not count. A relay still connecting counts as not connected, so
for the first seconds after a start the relay check reads red. A relay that is connected but has
stopped returning the bunker's delivery checks counts as not delivering (#157, see
[Delivery checks and the look-back](#delivery-checks-and-the-look-back-157)). Each relay in
`checks[].relays` then has `last_echo_at`, when a check last came back, and `delivering`. Both are
left out until a check has come back from that relay since the bunker started.

The frontend reads a `warn` on `administrator` as "no administrator yet": a key that signs in but
is not registered is then told how the first administrator is set, not to ask one (#74).

Every role can read status, so `detail` is fixed wording plus relay URLs: never raw errors, paths
or keys. The raw error is in the bunker log.

### Get Config
`GET /api/bunker/config`
Returns the public key and `key_storage`, which is always `encrypted` (#94). The configuration is
read-only over the API: the signing key is imported with `bunker import-key`, and neither the key
nor where it is stored is ever returned.

### Team Management
`GET /api/bunker/team`
Returns an array of team members.

`POST /api/bunker/team`
Adds a new team member. Valid roles are `administrator` and `signer` (#77, #143); older names,
such as `user` and `viewer`, are refused with 400. The pubkey may be an
npub or hex; it is stored as hex, and a key already registered, in either form, gets 409. The
bunker's own key cannot be registered, nor any identity's. `identities`, a list of identity keys,
names the departments they join as a `member`, once grants decide who may use each (#103, #147);
an administrator only identity is 409. A department lead (#147) registers a `signer` only, into one
or more departments they lead (`403 {"error":"not_your_department"}` otherwise), under every other
check. The member and their grants are stored in one transaction, and `member_added` names the
departments in its detail, with the lead or administrator as actor.

`DELETE /api/bunker/team/:id` removes a member, except the only administrator (409).

`GET /api/bunker/team/by-pubkey/:pubkey` returns one member by npub or hex, or 404
`{"error":"not_registered"}`.

`PATCH /api/bunker/team/:id` with `{"role":"administrator"|"signer"}` changes a member's
role in place (#99). A role that is not one of the two is 400, an id that is not a UUID is 400, an
unknown member is 404, and demoting the only administrator is 409. Setting the role a member already
has is 200 and changes nothing. Both roles sign, so a member keeps their own NIP-46 connections and
unused tokens through a role change (#143); what an administrator issued for other members ends
when they are made a signer, except in a department they lead (`issuer_lost_access`). The change is recorded with the administrator who made
it, in one transaction
(`Database::change_member_role_as`, which the `BANCWR_ADMIN_PUBKEY` bootstrap also uses to promote).

### Your own signatures (#77)
`GET /api/bunker/logs/mine` (administrators and signers) returns the caller's own 20 most recent
signatures, newest first, in the same shape as `GET /api/bunker/logs`: those made through a
connection attributed to the caller (`member_pubkey`), never another member's. An administrator sees
only their own here; everyone's is on `GET /api/bunker/logs`. The signer dashboard shows them.

Example:
```bash
curl -X POST http://localhost:3000/api/bunker/team \
  -H "Content-Type: application/json" \
  -d '{"name":"Alice","pubkey":"npub1...","role":"signer"}'
```

Example:
```bash
curl http://localhost:3000/api/bunker/status
```

Response:
```json
{
  "status": "degraded",
  "pubkey": "npub1...",
  "version": "0.1.0",
  "checks": [
    { "name": "signer", "status": "pass", "detail": "The signing key signs and verifies." },
    { "name": "database", "status": "pass", "detail": "The database answers." },
    {
      "name": "relays",
      "status": "warn",
      "detail": "1 of 2 relays connected. Not connected: wss://relay.damus.io",
      "relays": [
        { "url": "wss://relay.nsecbunker.com", "connected": true },
        { "url": "wss://relay.damus.io", "connected": false }
      ]
    }
  ]
}
```

### Get Logs
`GET /api/bunker/logs?limit=&before=`
Returns one page of the signing log, newest first (#96). Without parameters, the newest 100, as
before. `limit` is 1 to 500. `before` continues after a page: the last entry's `timestamp` and
`id`, joined by `|` (`2026-06-01T12:00:00.000000+00:00|<id>`), URL-encoded. A short page is the
last. A bad `limit` is `400 invalid_limit`; a `before` that is not a timestamp and an id is
`400 invalid_cursor`.

Example:
```bash
curl http://localhost:3000/api/bunker/logs
curl 'http://localhost:3000/api/bunker/logs?limit=500&before=2026-06-01T12%3A00%3A00.000000%2B00%3A00%7C<id>'
```

Response:
```json
[
  {
    "id": "...",
    "event_id": "...",
    "pubkey": "<hex>",
    "event_kind": 1,
    "timestamp": "2024-01-01T12:00:00Z",
    "member_pubkey": "<hex>",
    "member_name": "Alice",
    "connection_id": "..."
  }
]
```

- `pubkey` is the key that asked for the signature: the NIP-46 app's key, not the member's.
- `member_pubkey` is the vault member the app's connection was made for, and `connection_id` the
  connection that signed (diogel-io/workspace#38). Entries logged before that change are
  attributed at upgrade to the connection the app held when it signed; any no connection accounts
  for have both as `null`.
- `member_name` is that member's name, read when the log is, so it is `null` once they have been
  removed.

### Export the log and audit events (#96)
`GET /api/bunker/logs/export?format=csv|jsonl&from=YYYY-MM-DD&to=YYYY-MM-DD`
Downloads every signature and every audit event between two UTC dates, both included, oldest
first, as `text/csv` (RFC 4180, CRLF, with a header row) or `application/x-ndjson` (one JSON
object per line). `format` defaults to `csv`. A missing, malformed or reversed range is
`400 invalid_range`; another format is `400 invalid_format`. The body is streamed in batches of
1,000 rows, with `Content-Disposition: attachment; filename="bancwr-log-<from>-<to>.<ext>"`. The
export is itself recorded as an audit event before its rows are read, so it appears in its own
output.

Each row has these fields, in this order:

| Field | Signature | Audit event |
|-------|-----------|-------------|
| `time` | When it was signed, UTC, `YYYY-MM-DDTHH:MM:SS.ffffffZ` | When it was recorded, the same |
| `source` | `signature` | `audit` |
| `action` | `signed` | One of the actions below |
| `event_kind` | The kind signed | empty |
| `event_id` | The signed event's id | empty |
| `member_pubkey`, `member_name` | The member the connection is for, with their name now (empty once removed) | The member it concerns, with their name when it was recorded |
| `connection_id`, `token_id` | The connection that signed | The connection or token it concerns |
| `client_pubkey` | The NIP-46 app's key that asked | The app's key, for a connection |
| `actor_pubkey` | empty | Who did it; empty for the bunker itself or the app |
| `detail` | empty | Fixed values: a reason, permissions, a role change, counts, a peer's key |

Event content is never recorded or exported, and neither is a decrypt's plaintext or ciphertext. In
CSV, a value that starts with `=`, `+`, `-`, `@`, a
tab or a carriage return gets a leading `'`, so a member's or app's name cannot run as a formula in
a spreadsheet.

Audit actions, each recorded in the same transaction as the change:

| `action` | When | `detail` |
|----------|------|----------|
| `token_issued` | An administrator issues a connection token | `perms=…;expires_at=…`, then `;connection_lifetime_hours=…` when it has one, and `;rate_per_minute=…;rate_burst=…` when its rate limit is not the default (#101) |
| `token_revoked` | A token is revoked, or ends with its member's removal, demotion or a restore, or their grant of its identity being removed (#103), or is used up by a `connect` that was refused (no actor; the app's key in `client_pubkey`) | `reason=revoked`, `member_removed`, `role_changed`, `restored`, `access_removed`, `identity_retired` (#146) or `issuer_lost_access` (then `;issued_by=…`); for a refused `connect`, `reason=connect_refused;refusal=…`: `other_identity`, `member_removed`, `member_cannot_sign`, `no_identity_access` or `nothing_grantable` |
| `connection_created` | An app connects with a token | `perms=…`, then `;expires_at=…` when it has a lifetime |
| `connection_revoked` | A connection ends | `reason=revoked`, `logout`, `replaced`, `member_removed`, `role_changed`, `restored`, `expired`, `access_removed` (#103), `identity_retired` (#146) or `issuer_lost_access` (then `;issued_by=…`) |
| `member_added`, `member_removed` | Team changes, by an administrator, or a lead registering a signer (#147) | `role=…`, then `;departments=…` when they join departments as they are added |
| `member_role_changed` | An administrator changes a role (#99), or the `BANCWR_ADMIN_PUBKEY` bootstrap promotes | `from=…;to=…` |
| `relays_changed` | An administrator saves the bunker relays | `relays=…` |
| `retention_changed` | An administrator sets the retention policy | `max_age_days=…;max_rows=…` |
| `logs_pruned` | The policy deleted rows | `signatures=…;audit_events=…` |
| `logs_exported` | An administrator exports | `format=…;from=…;to=…` |
| `restored` | `bunker restore` revoked connections and tokens | `connections=…;tokens=…;backup_created_at=…`, when the restored backup was taken (RFC 3339, UTC) |
| `nip44_decrypt`, `nip04_decrypt` | A NIP-46 app asks the bunker to decrypt (#97) | `peer=…`: the hex key of the other party |
| `approval_requested` | A `sign_event` of a kind that needs approval is held (#102), or a request the connection isn't granted, on one with `ask_ungranted` (#163) | `request=…;kind=…;event_id=…`, or for an encryption call `request=…;method=…;digest=…`; then `;ungranted=true` for a request it isn't granted. Never the content or payload |
| `approval_approved`, `approval_rejected` | An administrator or a lead of its department (#147) decides a held request (#102) | As `approval_requested`, then `;scope=always` on an approve always (#163), `;via=grant` on a request an approve always settled, `;self=true` on an approval by the connection's own member, and `;note=…` when given |
| `approval_expired` | Nobody decided in time (#102) | As `approval_requested`, then `;timeout_seconds=…` |
| `approval_cancelled` | The request's connection ended while it waited (#102), or an encryption call's other party became a NIP-46 app's key (#163) | As `approval_requested`, then `;reason=connection_ended` or `;reason=peer_refused` |
| `connection_permission_added` | An approver chose approve always (#163): the kind or method was added to that connection, never its token | `perm=…`: `sign_event:<kind>` or the method |
| `identity_added` | `bunker import-key --add` adds an identity (#103), with no actor, or an administrator creates one in the console (#146), as actor | `label=…` |
| `identity_retired` | An administrator retires an identity (#146) | `label=… connections_revoked=… tokens_revoked=…` |
| `identity_renamed` | An administrator renames one | `label=…` |
| `identity_access_granted`, `identity_access_removed` | An administrator or a lead (#147) adds a member to a department (grants them its identity), or removes them. Also recorded with no actor for each member the bunker grants the primary when grants start to matter | `role=member` or `role=lead` on a grant; `reason=grants_matter` on the bunker's own |
| `department_lead_appointed`, `department_lead_removed` | An administrator appoints a lead, a lead creates an identity (#147), or a lead is made a member | `role=lead` on a new grant; `from=…;to=…` on a changed one |
| `department_migrated` | Migration 19 made an existing grant a department membership (#147), one per grant, with no actor | `role=member;granted_at=…` |
| `identity_admin_only_changed` | An administrator marks or unmarks an identity administrator only, or `import-key --admin-only` does (#147) | `admin_only=true` or `admin_only=false` |
| `connection_rate_limited` | A NIP-46 app is refused for going over its connection's rate limit (#101), at most once a minute per connection | `rate_per_minute=…;burst=…` |

A decrypt changes nothing, so it has no transaction of its own: its event is written before the
bunker decrypts, and if that write fails nothing is decrypted. The event names the member, the
connection, its token and the app, and has no actor. A decrypt that fails, such as a malformed
ciphertext, is still recorded. Encrypting is not recorded: it shows the app nothing, and a message
the app then sends is signed, and that signature is.

Upgrading to this version adds the audit events table and fills it from what the database already
held: each token's issue and revocation and each connection's creation and revocation, with the
administrator where a column recorded one. Changes to the team before the upgrade were never
recorded, so they are not there.

Example:
```bash
curl -OJ 'http://localhost:3000/api/bunker/logs/export?format=csv&from=2026-06-01&to=2026-06-30'
```

### Log retention (#96)
`GET /api/bunker/logs/retention` returns the policy, and `PUT` sets it:

```json
{ "max_age_days": 365, "max_rows": null, "min_age_days": 30, "min_rows": 10000 }
```

`max_age_days` deletes rows older than that many days; `max_rows` deletes the oldest rows over that
many. Each applies to the signing log and to the audit events separately. `null` is no limit, and
both `null`, the default, keeps everything. A policy under 30 days or 10,000 rows is refused
(`400 invalid_max_age`, `400 invalid_max_rows`), so a mistake cannot wipe the trail. `PUT` takes
`max_age_days` and `max_rows`, applies the policy at once, and returns it. The bunker applies it
again at start and every hour, deleting 1,000 rows at a time, and records each change and each
prune that deleted anything.

## NIP-46 Remote Signing
The bunker supports the NIP-46 remote signing protocol (read at nips commit `0046368a`). When
enabled, it connects to the specified Nostr relays and answers requests addressed to its key, as
kind 24133 events encrypted with NIP-44 (or NIP-04, which older clients still send; each is
answered in the scheme it used). It answers relays' NIP-42 AUTH challenges with its key.

### Configuration
Enable NIP-46 in your `.env` file or environment variables:

```env
NIP46_ENABLED=true
```

Then choose the bunker's relays in the console (see [Bunker relays](#bunker-relays-78)), or pin
them with `NIP46_RELAYS`, which overrides the console:

```env
NIP46_RELAYS=wss://relay.nsec.app,wss://relay.damus.io
```

With NIP-46 on and no relays from either, the bunker still starts and listens for a list to be
saved; until then the relay check is red and no token can be issued.

### Bunker relays (#78)
The relays the bunker reaches NIP-46 apps through, and that every `bunker://` string carries. They
are the bunker's own, kept in its database (`bunker_relays`) and never published to Nostr; members'
NIP-65 relay lists are separate.

Which list is in force:

- **`NIP46_RELAYS`, when set and non-empty, always decides** (`source: "environment"`). A list saved
  in the console is then ignored (the bunker logs this at startup), and cannot be changed over the
  API. Unset the variable and restart to manage the relays in the console. There is no seeding:
  the variable's relays are never copied into the database.
- Otherwise, **the list an administrator saved** (`source: "console"`).

Token `bunker://` strings, the `relays` health check and the running relay client all use the list
in force.

`GET /api/bunker/relays` (administrators) returns it in order, with whether each relay is connected
now:

```json
{
  "source": "console",
  "nip46_enabled": true,
  "relays": [
    { "url": "wss://relay.nsec.app", "connected": true },
    { "url": "wss://relay.damus.io", "connected": false }
  ]
}
```

`PUT /api/bunker/relays` (administrators) with `{ "relays": ["wss://…", …] }` replaces the saved
list whole, in that order, applies it to the running relay client at once (new relays are added,
connected and subscribed to NIP-46 requests; dropped ones are disconnected), and answers as `GET`
does. Addresses are normalised (host lowercased, a trailing slash on an empty path dropped). It is
refused, with `{ "error", "message" }`, and nothing saved:

| Status | `error` | When |
|--------|---------|------|
| 409 | `relays_from_environment` | `NIP46_RELAYS` is set |
| 400 | `invalid_relay_url` | not `wss://`, or `ws://` other than `localhost`, `127.0.0.1` or `[::1]`; credentials or a `#fragment`; over 255 characters |
| 400 | `duplicate_relay` | the same relay twice, after normalising |
| 400 | `too_many_relays` | more than 6 |
| 400 | `no_relays` | an empty list while NIP-46 is on |

An app learned the bunker's relays from its `bunker://` string. Removing a relay it uses cuts it off
until it reconnects with a new string, which always carries the current list; the console warns
before such a save. An app that asks `switch_relays` is told the current list (#148).

Each relay in the `GET` answer also has `last_echo_at` and `delivering` once a delivery check has
come back from it (#157), as in the status's relay check.

### Delivery checks and the look-back (#157)
A relay can keep its connection open and stop sending events, so the bunker looks connected while
no request reaches it. And a request sent while the bunker restarts, or while a relay reconnects,
used to be missed, because each subscription started at the moment it was made.

**Delivery checks.** Every `BANCWR_RELAY_CHECK_SECONDS` (60 to 3600, default 180), the bunker sends
each connected relay a kind 24133 event addressed to its primary identity. It's signed with a key
made fresh each time the bunker starts, never one of the bunker's, and tagged
`["t", "bancwr-delivery-check"]`. It goes out on a connection of its own, which doesn't
authenticate with NIP-42, and the bunker expects it back through its NIP-46 subscription.

- A relay that has returned a check and then misses 2 in a row is sent the subscription again, and
  counts as not delivering until a check comes back. The bunker log has a warning each time.
- A relay that has never returned a check isn't marked as failing. A relay that only takes events
  from authenticated authors refuses the checks, and it may still deliver requests.
- An event with the tag is never handled as a request, whoever sent it, and its key is never
  recorded as a NIP-46 sender. Apps' own relays (#148) aren't checked.

**The look-back.** Every subscription asks for requests from `BANCWR_NIP46_WINDOW_MINUTES` back (1 to
60, default 10). Kind 24133 is ephemeral, and NIP-01 doesn't expect relays to store it, so this
recovers a request only from a relay that keeps these events for a while. On other relays, a request
sent during a restart is still lost, and its app waits until its own timeout.

**The replay guard.** A request whose `created_at` is more than the window in the past, or more than 5
minutes in the future, is ignored, with a debug line in the log. An app whose clock is that far out
can't use the bunker.

Every request from a connected app is recorded in `nip46_handled_events` (its event id, sender and
times, never its content) before it is handled, so it is handled once, however many relays deliver
it and whether or not the bunker restarted in between. A crash between recording a request and
answering it drops that request rather than answering it twice. A request from a key with no
connection isn't recorded: the bunker refuses it whatever it asks, and a repeated `connect` finds
its token used up. So nobody without a connection can add to the table.

Entries are kept for the largest window any setting allows (60 minutes) plus the 5 minutes, so a
restart with a larger window still finds them, and pruned hourly.

One app's requests are recorded no faster than the highest rate limit a connection can have (600 a
minute, with a burst of 100), whatever the method and whatever the connection's own limit. A
request beyond that is ignored and logged before it is recorded, so a later copy is tried again. A
copy of a request already handled costs nothing. At most 45,000 entries are kept for one app, which
is more than that rate allows in the 70 minutes an entry can be kept (a request dated 5 minutes
ahead stays until it is 65 minutes old).

About 200,000 are kept in all. Once that many are, an app's request is ignored and logged only
while that app holds an equal share of them or more, counted over the apps that hold any. An app
that has sent little is still answered, and the table grows past 200,000 only by what such apps
send. That has no fixed upper bound: it grows with the number of connected apps. At either limit, entries no window accepts any more are dropped first. An entry inside the
window is never forgotten, because its request could then be replayed.

### Connecting an app (#53)
Turning NIP-46 on connects nothing by itself: an app connects only with a **connection token** an
administrator issues for a member, or a signer issues for themselves (#142).

```bash
POST /api/bunker/connections/tokens
{ "for_pubkey": "npub1…", "label": "Damus on my phone", "kinds": [1, 7], "methods": ["nip44_encrypt", "nip44_decrypt"], "expires_in_hours": 24 }
```

- `for_pubkey` is the vault member the connection is attributed to (the caller when omitted). It
  must be a member with a recognised role, an administrator or a signer: a member whose stored
  role is not recognised gets `400 {"error":"member_cannot_sign"}` (#77, #143). Removing the member later ends their tokens and
  connections.
- A signer issues only for themselves (#142): any other `for_pubkey` is
  `403 {"error":"forbidden_member"}`, and any `approval_kinds` or `ask_ungranted` is
  `403 {"error":"approval_admin_only"}`, since approval is an administrator's control. Everything
  else below applies as it does to an administrator, identity grants included. A signer lists
  (`GET`) and revokes (`DELETE /api/bunker/connections/tokens/:id`) only tokens issued for them;
  another member's is a 404, as an unknown one is. An administrator lists and revokes all but
  those on another member's own key (#138), which are a 404 to them too, and each token's
  `issued_by` records who issued it.
- `kinds` are the event kinds the app may sign. Nothing else is ever signed: there is no
  "everything" grant.
- `methods` are the encryption methods it may call (#97), any of `nip44_encrypt`, `nip44_decrypt`,
  `nip04_encrypt` and `nip04_decrypt`; none when omitted. Anything else is
  `400 {"error":"invalid_methods"}`. A token needs at least one kind or method, or it is
  `400 {"error":"invalid_kinds"}`, so a token may allow encryption alone.
- The token's permissions are stored as NIP-46 writes them: `sign_event:<kind>` for each kind, and
  each method by its name. If the app asks for permissions in `connect`, it gets those of them the
  token allows, and is refused if that leaves nothing.
- A `connect` with the token's secret that is refused for another reason than the token itself
  (it is addressed to another identity, the member is gone, has no recognised role or may no longer use
  the identity, or nothing it asks for is allowed) **uses the token up**: the answer ends
  `. The token is now used up: ask an administrator for a new one`, the token is listed as used,
  with no connection, and it is recorded as `token_revoked`, `reason=connect_refused`. Issue a new
  one. An unknown, used, revoked or expired token is left as it is.
- The token is valid for 1 hour to 7 days (24 hours by default), and **for one connection only**.
- `connection_lifetime_hours` (#98), 1 to 8,760 (365 days), is how long the connection lasts,
  counted from when the app connects; anything else is `400 {"error":"invalid_lifetime"}`. Omitted,
  the connection lasts until it is revoked, as before. The token's own validity only bounds when it
  can be used to connect. A lifetime cannot be extended: issue a new token.
- `rate_per_minute`, 1 to 600, and `rate_burst`, 1 to 100, are the connection's rate limit (#101).
  Each defaults on its own, to 60 and 20; anything else is `400 {"error":"invalid_rate_limit"}`. See
  [Rate limits](#rate-limits-101).
- `approval_kinds` (#102) are the kinds held for an administrator's approval before signing. Each
  must be one of `kinds`, or it is `400 {"error":"invalid_approval_kinds"}`; none when omitted. See
  [Approval before signing](#approval-before-signing-102).
- `ask_ungranted` (#163), `false` when omitted, holds a request the connection isn't granted for
  approval rather than refusing it. See [Holding ungranted requests](#holding-ungranted-requests-163).
- `identity` (#103), an npub or hex, is the identity the connection signs as: the primary when
  omitted. One the bunker does not hold is `400 {"error":"invalid_identity"}`, and one the member
  may not use is `400 {"error":"no_identity_access"}`. See
  [More than one identity](#more-than-one-identity-103).
- The response's `uri` is the `bunker://` string to give the app. It carries the token's secret,
  which is shown this once: the bunker stores only its SHA-256 hash.

Every app signs as **the bunker's key**: "for a member" is attribution, not a separate key.
Connections are stored, so they survive a restart. `GET /api/bunker/connections` lists them (an
administrator sees all but those on another member's own key, #138; a signer only those for
their key), with the app's self-reported name,
URL and image marked unverified (`metadata_verified: false`): NIP-46 lets an app name itself, and
that is never used to decide anything. A connection ends when the app sends `logout`, an
administrator (any but one on another member's own key, #138) or the member it was made for
(their own) revokes it
(`DELETE /api/bunker/connections/:id`; another member's is a 404, and `revoked_by` records who),
or its member is removed (`member_removed`). A connection or unused token that one member issued
for another also ends when the issuer may no longer manage connections for its identity
(`issuer_lost_access`): they are removed from the vault, made a signer from an administrator, or
lose their lead of its department. One an administrator issued in a department they still lead
stays. Upgrading applies this once to what is already there (migration 24): a connection or
unused token whose issuer was removed or lost that role earlier ends at the first start, each
recorded, and the start-up log says how many. The same rule is checked again in the transaction
that stores a token or a `nostrconnect://` connection for another member, so one is refused
(403 `forbidden_member`) if its issuer stopped managing the identity after the request was
checked. The members they were for connect their apps
again. A request from a connection whose member's stored role
is not recognised is refused as a removed member's is, and a token issued for one does not connect.
Connections revoked by a role change before #143 keep their reason, `role_changed`.

A connection with a lifetime (#98) has an `expires_at`, and `null` without one. From that moment
every request is refused. The first is answered `This connection has expired`, and the connection
is marked revoked with the reason `expired`, no `revoked_by`, and `revoked_at` equal to its
`expires_at`, so the record shows when access ended. That is recorded as `connection_revoked`,
`reason=expired`, and logged. Later requests get `Not connected`, as any ended connection's do. The
bunker also marks expired connections at start, every hour, before listing connections, and before
an app connects again, so one that is never used again is still shown as ended.
Tokens and the token just issued return `connection_lifetime_hours`, `null` when there is none.
Tokens, connections and the token just issued return `rate_per_minute` and `rate_burst`, the limit
in force (#101), `approval_kinds` (#102), `ask_ungranted` (#163), and `identity_pubkey`, the
identity it signs as (#103).

Supported methods: `connect`, `get_public_key` (hex), `sign_event`, `ping`, `switch_relays` (no
change), `logout`, and the encryption methods below. Tokens, connections and the token just issued
list `kinds` and `methods` separately.

### Connecting an app as your own key (#138)
A member whose own key the bunker holds (see "More than one identity") issues tokens for it here:

```bash
POST /api/bunker/connections/own-tokens
{ "identity": "<hex or npub of their own key>", "label": "Damus on my phone", "kinds": [1, 7], "approval_kinds": [1] }
```

The body is the same as for `/connections/tokens`, but the token is always for the caller, who
must own `identity`: any other key, or none, is `403 {"error":"not_your_identity"}`. The owner
may set `approval_kinds` and `ask_ungranted`, and decides those requests alone; nobody else sees
them. The administrators' `/connections/tokens` refuses an owned key with
`403 {"error":"owned_identity"}`, for everyone, the owner included. If the owner is removed from
the bunker or can no longer sign, their apps on the key stop signing at the next request.

### Connecting an app from its nostrconnect:// code (#148)
Some apps never ask for a `bunker://` string: they show their own `nostrconnect://` code, usually as
a QR code, and wait for a signer to answer it. A member pastes that code under **Connect an app** on
the Connections page.

```bash
POST /api/bunker/connections/nostrconnect/preview
{ "uri": "nostrconnect://<app key>?relay=wss%3A%2F%2Frelay.example.com&secret=…&perms=sign_event%3A1&name=…" }

POST /api/bunker/connections/nostrconnect
{ "uri": "nostrconnect://…", "for_pubkey": "npub1…", "identity": "npub1…", "kinds": [1], "methods": [], "connection_lifetime_hours": 720 }
```

- The preview changes nothing. It returns the app's key, its name and URL (unverified), the relays
  it chose and whether each is one of the bunker's, what it asked for, and whether its key is
  already connected. It never returns the secret, and drops the image: loading an address the app
  chose would tell its owner the operator's IP address.
- A code needs a `secret` and 1 to 3 `relay`s, each `wss://`, `ws://` on this machine, or one of the
  bunker's own relays as configured. Anything else is `400 {"error":"invalid_nostrconnect_uri"}`
  with a message saying what is wrong. rust-nostr 0.39's older form, with `metadata` and no secret,
  is refused that way: such apps can use a `bunker://` token.
- Connecting follows the token rules above, with the same fields and errors except the token's
  `label` and `expires_in_hours`: an administrator for any member who can sign, a signer only for
  themselves, as identities they may use, and without approval kinds.
- The app's `perms` only pre-fill the console. The connection gets what the member chose, and when
  the app asked for anything, only those of them it asked for (`sign_event` with no kind allows any
  kind). If that leaves nothing, it is `400 {"error":"nothing_grantable"}`.
- An app key with an active connection is `409 {"error":"already_connected"}`; revoke it first.
  NIP-46 off is `409 {"error":"nip46_disabled"}`.
- On success, `201` with the connection. The bunker then sends the NIP-46 `connect` response, from
  the identity chosen, NIP-44 encrypted, with the app's secret as its result, on the app's relays.
  If none of them takes it, the connection is revoked at once (`connect_undelivered`) and the answer
  is `502 {"error":"connect_undelivered"}`.
- While the connection lasts, the bunker also listens on the app's relays, for that app's requests
  only, and answers there as well as on its own. It never answers NIP-42 AUTH there. It answers
  `switch_relays` with its own relays, which nostr-tools apps follow at once. It stops listening
  within seconds of the connection ending.
- The connection is listed, revoked and logged as any other, with `app_relays` naming the relays the
  app chose. It is recorded as `connection_created` with the member who made it as actor and
  `via=nostrconnect`. Behind it is a token row created already used, which is not listed as a token.

### Encryption (#97)
`nip44_encrypt`, `nip44_decrypt`, `nip04_encrypt` and `nip04_decrypt` take
`[<third_party_pubkey>, <payload>]`, the pubkey in hex, and encrypt or decrypt with the bunker's
key: NIP-44 version 2, or NIP-04 for older apps. Each is a separate permission. A connection without
it gets `Forbidden: this connection may not call <method>`, and nothing is encrypted, decrypted or
recorded.

The other party may be anyone, or the bunker's own key (NIP-51 private lists encrypt to oneself),
but never the key of a NIP-46 app: one that has connected to this bunker, active or not, or that
has sent it any NIP-46 request, whether or not it ever connected:
`Forbidden: <method> is not allowed with a NIP-46 app key`. The bunker records the key of every
request it reads, before handling it (migration 14). The traffic between apps and the bunker
is encrypted with the bunker's key, so without this an app could read another app's requests and
answers, or write some of its own.

A decrypt grant covers every message sent to the bunker's key, from anyone: it cannot be limited to
particular senders. Each decrypt is recorded (see the audit actions above). A NIP-17 inbox decrypts
twice for each message, a gift wrap and then its seal, so an app reading direct messages adds
audit events quickly; a retention policy bounds them.

### Rate limits (#101)
Each connection may use the bunker's key only so fast, so a runaway bot or a compromised app cannot
sign or decrypt without limit. NIP-46 traffic arrives over relays, so no reverse proxy can do this:
the bunker does it, per connection, as a token bucket. The bucket holds `rate_burst` requests and
refills at `rate_per_minute`; a request that finds it empty is refused.

- **What counts:** `sign_event`, `nip44_encrypt`, `nip44_decrypt`, `nip04_encrypt` and
  `nip04_decrypt`, the methods that use the key for the app. `connect`, `ping`,
  `get_public_key`, `switch_relays` and `logout` do not.
- **When:** once the request's connection is found, before its permissions are checked and before
  any work. A flood of requests for kinds the app may not sign is limited too, and a refused decrypt
  decrypts and records nothing.
- **The limit:** set when the token is issued, and copied to the connection. 60 a minute with a
  burst of 20 by default; from 1 to 600 a minute, with a burst of 1 to 100. There is no unlimited
  setting. A connection's limit cannot be changed: issue a new token.
- **A refusal** is answered
  `Rate limited: this connection may make <n> requests a minute (burst <b>). Try again in <s> s`.
  The first refusal, and then at most one a minute per connection however hard the app pushes, is
  logged as a warning (connection, member and app key) and recorded as `connection_rate_limited`
  with no actor. If recording fails, that is logged, and the request is still refused.
- **The count:** `GET /api/bunker/metrics` returns `nip46_rate_limited`, the requests refused since
  the bunker started, beside `http_requests`, `nip46_connections` and `total_signatures`. The
  dashboard shows it.
- **In memory:** the buckets are kept in memory. A restart refills them all, and the hourly sweep
  drops those that are full. Each connection has its own bucket, so a member with several
  connections has several.

Not limited: a refused request still costs the bunker a decrypt of the request, an encrypted reply
and a relay event, so the limit bounds what the app gets done, not relay traffic. Requests from keys
with no active connection are not limited either: each is refused as `Not connected` after one
indexed lookup.

Upgrading: tokens and connections from before #101 have no stored limit, so they get the default,
60 a minute with a burst of 20, from the upgrade (migration 11).

### Approval before signing (#102)
A token can mark some of its kinds as needing approval (`approval_kinds`). A `sign_event` for one of
them is not signed: it is held until an administrator, or a lead of the department whose identity
the connection signs as (#147), approves or rejects it in the console, under **Approvals**. Other kinds sign as before, and so do all connections made without approval kinds.

- **The app waits.** The bunker answers a held request at once with a NIP-46 auth challenge,
  `{"id":…,"result":"auth_url","error":"<console>/approvals/<id>"}`, then sends the real answer later
  under the same request id. `<console>` is `BANCWR_CONSOLE_URL`, which compose sets from
  `NUXT_SITE_ORIGIN`; without it no challenge is sent, and the request still waits. nostr-tools'
  `BunkerSigner` waits for the answer with no time limit of its own; rust-nostr's `nostr-connect`
  waits as long as the app's own request timeout. An app that gives up first never sees the answer.
- **Checks, in order:** whether a request already waits under the request id (#155, below); the
  rate limit (#101), so held requests count against it; the permission for the kind; then the hold. At most 20 requests wait for one connection and 200 for the bunker;
  past that, `Too many requests are waiting for approval`. Each hold is recorded as
  `approval_requested` first, and refused if that cannot be written.
- **Held once (#155).** A request that arrives again on the same connection under the request id of
  one still waiting, with the same method and params, is that request: nothing more is held,
  recorded or sent, and its answer goes out once, when it is decided. This is checked before the rate
  limit, so a resend doesn't count. A request that reuses a waiting request's id for anything else is
  refused with `A request with this id is already waiting for approval`, and the waiting request is
  unchanged. The bunker compares a SHA-256 of the method and params, not the content itself. A
  request being decided still counts as waiting, so a copy arriving during an approval isn't held
  again. Once a request is decided, times out or is cancelled, its id is free again.
- **`GET /api/bunker/approvals`** lists the requests waiting, oldest first: all for an
  administrator, their own for a signer, and for a lead also those that would sign as their
  department's identity (#147). Each shows the event as it will be signed (`kind`,
  `content`, `tags`, `created_at` and `event_id`, under the bunker's key), the member, the
  connection, the app's self-reported name, and when it was asked and times out.
- **`POST /api/bunker/approvals/:id/approve`** with `{"event_id":"…","note":"…"}`, for
  administrators and the leads of the department whose identity the connection signs as (#147). `event_id` must be the one shown, or it is `409 {"error":"event_changed"}`, and
  the request still waits. The connection is checked again: if it has ended, or may no longer sign
  the kind, the request is cancelled, the app told, and it is `409 {"error":"connection_ended"}`.
  Otherwise the event is signed, logged as a signature, recorded as `approval_approved` with the
  approver, and sent to the app. When the approver holds the connection themselves, the detail
  ends `;self=true`.
- **`POST /api/bunker/approvals/:id/reject`** with `{"note":"…"}` (optional), for the same
  people.
  Nothing is signed; the app is told `Rejected by an approver`, then `: <note>`.
- Either on a request no longer waiting (decided, timed out or unknown) is `404`. Notes are one
  line of at most 280 characters, recorded in the audit `detail`, and shown to the app on a
  rejection.
- **Timeouts.** A request nobody decides within `BANCWR_APPROVAL_TIMEOUT_MINUTES` (1 to 1,440,
  30 by default) ends: the app is told `Approval timed out after <n> minutes: nothing was signed`,
  recorded as `approval_expired`. One whose connection ends while it waits (logout, revoked,
  expired, its member removed, a restore) is cancelled within 15 seconds:
  `This connection ended: nothing was signed`, recorded as `approval_cancelled`.
- **In memory only.** Waiting requests, with their content, are kept in the bunker's memory and
  never written to disk or into a backup. A restart drops them: the app gets no answer, and the
  audit log keeps the `approval_requested` with no outcome.
- **Signed after the app gave up.** If an app's own timeout is shorter and it gives up, a later
  approval still signs and sends the event, but the app is not listening, so it is never
  published. The signature is still in the signing log.
- **Who decides** (amendment 1, departments ADR, #147). Any administrator, and the leads of the
  department whose identity the connection signs as, each including for their own apps' requests.
  On an administrator only identity, administrators alone decide. A signer who leads no department
  is `403`; a lead is refused another department's request with `404`, as if it did not exist, and
  their own outside their departments with `403`. Signers see their own requests waiting, without
  the buttons. `GET /api/bunker/metrics` returns `approvals_pending`.

### Holding ungranted requests (#163)
A token with `ask_ungranted` gives its connection, or a connection made from a `nostrconnect://`
code with it, a way to ask for what it wasn't granted (amendment 2 to the signing approval ADR). A
`sign_event` for a kind it isn't granted, or a call to an encryption method it isn't granted, is
held as above instead of refused. Only administrators, and the leads of the identity's department,
may set it. Without it nothing changes.

- **Checks, in order:** the rate limit; the checks that refuse whatever is granted (the encryption
  methods' check on the other party, and the kind 27235 rule below); then the permission. A granted
  request goes on as before. An ungranted one is held, within the same bounds of 20 and 200 as
  approval kinds. Any other method is answered as before.
- **Kind 27235.** An ungranted login is refused, never held, when the origin (scheme, host and port)
  of its `u` tag is `BANCWR_CONSOLE_URL`'s, when `BANCWR_CONSOLE_URL` isn't set, or when it has no
  single `u` tag that is an http or https URL (several `u` tags count as none). Otherwise it may be held and approved once, never always.
- **Listing.** Each request has `method`, `ungranted` and `can_approve_always`. A `sign_event` has
  the event fields as above. An encryption call has instead `peer_pubkey`, `payload` (an encrypt's
  plaintext, a decrypt's ciphertext) and `digest`, the hex SHA-256 over the method, the other
  party's key and the payload, one per line. A decrypt's result is never returned here.
- **Approving** takes `{"event_id":"…"}` for a `sign_event` or `{"digest":"…"}` for an encryption
  call, and `"scope"`: `"once"`, the default, or `"always"`. Neither binding is
  `400 {"error":"invalid_request"}`; another digest is `409 {"error":"request_changed"}`, and the
  request still waits. `"always"` for kind 27235, or for a request held for an approval kind, is
  `400 {"error":"not_grantable"}`. The connection is checked again: it must still have
  `ask_ungranted`, or have been granted the kind or method since, and an encryption call's other
  party must still not be a NIP-46 app's key, or the request is cancelled
  (`409 {"error":"connection_ended"}` or `409 {"error":"peer_refused"}`).
- **Approve always** adds the kind or method to that connection only, recorded as
  `connection_permission_added`, then records `approval_approved` with `;scope=always` and signs or
  runs the request. Every other request on that connection waiting for the same kind or method is
  then recorded with `;via=grant` and signed or run. The response's `settled` counts them.
- **Answers.** An encryption call that times out is told `Approval timed out after <n> minutes:
  nothing was encrypted or decrypted`, and one whose connection ends `This connection ended:
  nothing was encrypted or decrypted`. A decrypt is recorded as `nip44_decrypt` or `nip04_decrypt`
  when it runs, as any decrypt is.

### More than one identity (#103)
One bunker can sign as several Nostr keys, its **identities**, so an agency or a brand with several
accounts needs one deployment, not one per key. The key in `bunker-key.enc` is the **primary**.

Each identity that isn't administrator only is a **department** (#147, departments ADR): its members
are the members granted it, and each grant has a `role`, `member` or `lead`. A stored role that is
not one of those grants nothing. A **lead** manages their department: everything below marked "a
lead" applies only to identities they hold a `lead` grant on, checked on every request.

- **Creating one** (#146): `POST /api/bunker/identities` with `{"label":"…"}` (1 to 100
  characters), by an administrator, or a lead of any department, who is granted `lead` on the new
  identity in the same transaction, so it starts a department they lead (#147). The bunker reads the root credential from
  `BANCWR_ROOT_KEY_FILE`, as it does at start, generates a key, encrypts it, decrypts it back once
  to check it, and stores it. It is unlocked and listened for on the relays at once, without a
  restart. The response is `201` with the identity as `GET` lists it: never any key material, and
  the key is never logged or recorded. If the root credential can't be read, nothing changes and
  the answer is `503 {"error":"root_key_unavailable"}`. A generated key can't be exported, so it
  exists only in the database and its backups.
- **Retiring one** (#146): `DELETE /api/bunker/identities/:pubkey`, by an administrator, or a lead
  of its department (#147), which ends the department. In one
  transaction it revokes every active connection and unused token that signs as the identity
  (`identity_retired`), removes its grants, clears its encrypted key and sets `retired_at`. It
  leaves the running keyring and the relay subscription at once, so a request addressed to it gets
  no answer, as for any key the bunker does not hold. Its row stays, so the signing log, the audit
  trail and the export still name it, and its key can never be registered as a member. The answer
  is `{"success":true,"connections_revoked":…,"tokens_revoked":…}`. The primary is
  `400 {"error":"primary_identity"}`; an unknown or retired identity is `404`. A retired identity
  can't be renamed or granted, and a restart never tries to unlock it. Restoring a backup taken
  before it was retired brings it back.
- **Importing one** happens on the host, so a key you already have never passes through a
  browser: `bunker import-key --add --label "Brand B"`, with the key in `BUNKER_NSEC_FILE` (or
  `BUNKER_NSEC`) and `BANCWR_ROOT_KEY_FILE` set. It is encrypted under the same root credential, in
  the same `bancwr-key v1` format, and stored in the database, so a backup carries it. It refuses a
  key that is already an identity, the primary, or a team member's key. A running bunker loads it on
  its next restart. `--admin-only` marks it administrator only (#147). The plain-key rules of #94
  apply: while `BUNKER_NSEC*` is set, the bunker stays locked.
- **The primary administrator only** (#147), for a company root's own bunker: `bunker import-key
  --admin-only` writes the primary's encrypted key to the key file (`bunker-key.enc`), as any
  primary import does, and records the primary's row, with the mark, in the database. The key itself
  is never in the database. If the key is imported but the mark cannot be stored, the command says
  so and exits 1. Running it again stops at the existing key file, so finish in the console: remove
  the plain key, start the bunker, and select **Make administrator only** on the primary's card on
  **Departments** (see `docs/operating.md`).
- **Unlocking.** At start the bunker decrypts the primary, then every other identity, each of which
  must decrypt to the public key its row records. If any does not, the bunker stays locked, and
  `/health` says which, by its label.
- **Each is its own remote signer.** A token is issued for one identity (`identity`), its
  `bunker://` string names that identity's key, and the connection signs, encrypts and decrypts
  only as it. The bunker listens for requests to every identity on the same relays, and answers
  each as the identity its `p` tag names. An app connected to one identity that sends to another
  gets `Not connected`; a token for another identity is refused at `connect`
  (`This connection token is for another identity`). One app key holds one connection at a time.
- **Who may use which.** With only the primary and no leads, everyone may, exactly as before. Once
  there are several, or a department has a lead (#147), a signer needs a grant of either role for
  each identity, the primary included; adding the first other identity, or appointing the first
  lead, grants the primary to every member who may sign, in the same transaction, so nobody loses
  access. From then on grants decide for good, even after the last lead steps down, so nobody taken
  out of the primary's department regains it. Administrators may use every identity without a grant. An **administrator only**
  identity (#147) is used by administrators alone: it refuses grants and leads
  (`409 {"error":"admin_only"}`), and a primary marked so in a single-identity bunker is not used
  by signers. `identity_allowed` and `may_use_identity` in `src/db.rs` decide this, together. A member added through the API gets the identities in
  `identities`, or, from an administrator, the primary when it is omitted. An administrator sends
  `"identities":[]` to register someone into no department, which is the way to register a signer
  while the primary is administrator only. A lead must name at least one department, each one they
  lead. All of this, and whether grants matter yet, is read in the transaction that stores the
  member; until grants matter, `identities` is ignored and the member gets no grant. Removing a grant revokes their connections and
  unused tokens for that identity, as `access_removed`.
- **`GET /api/bunker/identities`** lists `pubkey`, `npub`, `label`, `is_primary`, `available`
  (unlocked in the running bunker), `admin_only` (#147), `my_role` (the caller's own role in its
  department, when they hold a grant) and, for administrators and its leads, `members` (leads
  included), `leads`, `grants_matter` (whether grants decide who may use the primary yet) and, on
  each identity but the primary, `usage` (`connections` and `tokens`: what retiring it would
  revoke). Retired identities
  are left out; an administrator gets them too with `?retired=true`, each with `retired_at`. `PATCH`
  renames one (`{"label":"…"}`, 1 to 100 characters), for an administrator or a lead of its
  department, and an administrator marks or unmarks it with `{"admin_only":true|false}` (#147).
  Marking is refused with `409 {"error":"has_members"}` while anyone but an administrator may use
  it, so nobody loses access without their removal being recorded. A label and a mark in one
  request change together, or neither does. `PUT
  /api/bunker/identities/:pubkey/members/:member`, with an optional `{"role":"member"|"lead"}`
  (`member` by default), adds a member to the department or changes their role; `DELETE` removes
  them, revoking their connections and unused tokens for it. A lead adds `member`s, removes members
  and themselves, and may make themselves a `member`; appointing a lead, or removing or demoting
  another lead, is an administrator's. Making a lead a member keeps their grant and their own
  connections; what they issued for other members of the department ends, unless they are an
  administrator. A
  member whose stored role is not recognised is `400 {"error":"member_cannot_sign"}`, and a role
  that is neither, or a body that is not such an object, is `400 {"error":"invalid_role"}`, never
  read as `member`. A lead's authority, and whether the member is another lead, are read in the
  transaction that makes the change.
- **Its own profile, follows and relays** (#150): `POST /api/bunker/identities/:pubkey/sign`, by
  an administrator or a lead of its department (#147), signs an event the console built as the identity and returns it. The body
  is a template, `{"kind":…,"created_at":…,"tags":[…],"content":"…"}`, and nothing else: the
  bunker sets the identity's key, and any other field is `422`. It signs only kind 0 (the content a
  JSON object), kind 3, kind 10002, and kind 24242 for a Blossom upload: one `t` tag of `upload`
  and no other verb, one `x` tag with a SHA-256, and an `expiration` in the future and at most 6
  minutes away. `created_at` must be within 10 minutes of the bunker's clock, the content at most
  64 KiB, and the tags at most 10,000, each of 1 to 8 values of at most 1 KiB. Anything else is
  `400` with `kind_not_allowed`, `bad_created_at`, `too_large`, `bad_content`, `bad_tags` or
  `bad_upload_auth`, and nothing is signed or logged. An unknown or retired identity is `404`; one
  not unlocked in the running bunker is `409 {"error":"identity_unavailable"}`. Each signature is
  in the signing log with the administrator or lead as `member_pubkey` and `pubkey`, no
  connection, and `origin` `console`; the export gives them as `actor_pubkey`, `via=console` as
  `detail`, and no `client_pubkey`, since no app asked for it. The console publishes the events itself, to the identity's NIP-65 relays and the
  profile relays, never the bunker's. There is still no route that signs any kind.
- **Never a member's key.** No identity's key can be registered as a member, be
  `BANCWR_ADMIN_PUBKEY`, or sign in. `GET /api/bunker/status` lists every identity's key as
  `identities`, which sign-in reads.
- **A member's own key** (#138, member key custody ADR): `bunker import-key --add --label "Alex"
  --owner <npub or hex>` adds a key a member already has as an identity owned by that member
  (`owner_pubkey`). The owner must be a member who can sign, under a different key, and
  `--admin-only` can't be combined with it. Only the owner may use it: no grants apply, and
  administrators and leads have no access. It doesn't count towards "several identities", so a
  single-key bunker keeps working as before. `GET /api/bunker/identities` returns it, with
  `owner`, to its owner with its usage and to administrators without; signers who aren't the
  owner don't see it. `bunker remove-key --identity <npub or hex>` retires it from the host, with
  no console actor, and refuses any identity that isn't owned. The bunker's operator can always
  read it, as they can every identity's key.
- **Logs and exports.** The signing log and the logs API name the identity that signed
  (`identity_pubkey`); the export appends an `identity_pubkey` column, last, so the earlier columns
  keep their places. Identity audit events name it too, and for an owned key name its owner as
  `member_pubkey`, with `owned=true` in `detail`.
- **Not yet:** retiring or replacing the primary, exporting a key, loading an identity imported
  with `import-key --add` without a restart, and a separate root credential per identity. Every
  identity uses the bunker's relays for NIP-46. Leads reading their department's signing log is an
  open question in the departments ADR: the log stays with administrators.

## Podman

### Build & Run with Podman

1. Create the root credential and import the key, as
   [docs/operating.md](../docs/operating.md#by-hand) describes, and a `.env` file from
   `../.env.example`.

2. Ensure the Podman socket is running (required for `podman compose`):
   ```bash
   systemctl --user enable --now podman.socket
   ```

3. Start the service using Podman Compose:
   ```bash
   podman compose up -d
   ```

4. (Optional) Build the image with a different default port:
   ```bash
   podman build --build-arg DEFAULT_PORT=4000 -t bunker .
   ```

5. Check health:
   ```bash
   podman inspect --format='{{json .State.Health}}' $(podman compose ps -q bunker)
   ```

### Using GHCR

Prebuilt images are published to GitHub Container Registry. The pull commands and the
meaning of each tag are in the [root README](../README.md#podman-images); they are not
repeated here so there is only one place for them to go stale.

## Testing

To run all tests (unit and integration):

```bash
cargo test
```

To run only integration tests:

```bash
cargo test --test api_test
```

To run only unit tests:

```bash
cargo test --test config_test
cargo test --test signer_test
cargo test --test server_test
```

### Endpoint Tests

If you use an IDE that supports `.http` files (like RustRover or IntelliJ), you can run the endpoint tests located in `tests/endpoints/tests/`.

1. Ensure the server is running (e.g., `cargo run`).
2. Open `tests/endpoints/tests/health/health_get.http`.
3. Select the `local` environment from the environment selector.
4. Run the requests.

## Development

- Business logic should be in `src/` modules.
- `main.rs` should remain minimal.
- All tests live in the `tests/` directory.
- Use `RUSTFLAGS="-D warnings" cargo clippy` for linting.
- The crate is named `bunker`; the product is Bancwr.
- The database layer lives in `src/db.rs` and uses `rusqlite` with bundled SQLite.
  All UUIDs are stored as TEXT via `Uuid::to_string()` and all timestamps as TEXT
  via `DateTime<Utc>::to_rfc3339()`.

