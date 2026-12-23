
# Bancwr

[![CI](https://github.com/diogel-io/bancwr/actions/workflows/ci.yml/badge.svg)](https://github.com/diogel-io/bancwr/actions/workflows/ci.yml)
[![Release Backend](https://github.com/diogel-io/bancwr/actions/workflows/release-backend.yml/badge.svg)](https://github.com/diogel-io/bancwr/actions/workflows/release-backend.yml)
[![Release Frontend](https://github.com/diogel-io/bancwr/actions/workflows/release-frontend.yml/badge.svg)](https://github.com/diogel-io/bancwr/actions/workflows/release-frontend.yml)
[![Trivy Security Scan](https://github.com/diogel-io/bancwr/actions/workflows/trivy-security.yml/badge.svg)](https://github.com/diogel-io/bancwr/actions/workflows/trivy-security.yml)

## Status

Bancwr 0.1.0, the first release, is free and published for testing and public review: install it,
try it with your team and your apps, and tell us what breaks, what is unclear and what is missing.

- Bugs, questions and feedback: [open an issue](https://github.com/diogel-io/bancwr/issues).
- Vulnerabilities: report them privately, as [Security](#security) describes, never in a public
  issue.

## Podman Images

Images are published to GitHub Container Registry (GHCR). Backend and frontend share one version
and are released together.

**Bancwr has not been released yet.** There are no `v*` tags or
[GitHub releases](https://github.com/diogel-io/bancwr/releases), so `latest`, `<version>` and
`<major>.<minor>` are not published until the first release, `v0.1.0`. Until then only trunk builds
exist: `edge`, `master`, `sha-<short>` and `<semVer>`. The releases page is the record of what has
been released.

| Tag | Points at |
|-----|-----------|
| `latest` | The newest release, from the first release on. What `compose.yaml` follows, pinned to its version. |
| `<version>`, such as `0.1.0` | That release, from the first release on. Rebuilt weekly on fresh base images, so the digest can change; the code does not. |
| `<major>.<minor>`, such as `0.1` | The newest patch of that release line, from the first release on. |
| `edge` | Trunk: the latest `master` commit, not a reviewed release. |
| `master` | The same image as `edge`. |
| `sha-<short>` | One specific commit. |
| `<semVer>` | The GitVersion version of a trunk build, such as `0.1.0-127`. |

`compose.yaml` pins an exact version, so upgrading is a deliberate change to that file. Use
`edge` only to try what has merged but not been released.

The images are named `bancwr-diogel-backend` and `bancwr-diogel-frontend`. The names stay as they
are: renaming them would break every existing pull and `compose.yaml`.

Versions, tags, and the release process are described in [docs/releasing.md](docs/releasing.md).

### Backend
```bash
# The newest release (from v0.1.0 on)
podman pull ghcr.io/diogel-io/bancwr-diogel-backend:latest

# A specific release (from v0.1.0 on)
podman pull ghcr.io/diogel-io/bancwr-diogel-backend:0.1.0

# Trunk
podman pull ghcr.io/diogel-io/bancwr-diogel-backend:edge
```

### Frontend
```bash
# The newest release (from v0.1.0 on)
podman pull ghcr.io/diogel-io/bancwr-diogel-frontend:latest

# A specific release (from v0.1.0 on)
podman pull ghcr.io/diogel-io/bancwr-diogel-frontend:0.1.0

# Trunk
podman pull ghcr.io/diogel-io/bancwr-diogel-frontend:edge
```

### Verifying an image

Release images are signed and carry signed build provenance and an SBOM, all keyless from
Bancwr's release workflow (#104). Trunk images are not signed. Each GitHub release after
`v0.1.0` lists every image's digest, SBOM and their checksums. `v0.1.0` has none, so read its
digests from the registry, as [docs/releasing.md](docs/releasing.md#the-commands) shows. Verify
the digest before you deploy it, never a tag, with cosign 3 or later and the GitHub CLI:

```bash
gh release download v0.3.0 -R diogel-io/bancwr -p 'bancwr-diogel-backend-0.3.0.*'
sha256sum -c bancwr-diogel-backend-0.3.0.sha256
IMAGE=$(cat bancwr-diogel-backend-0.3.0.digest)

cosign verify "$IMAGE" \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com \
  --certificate-identity-regexp '^https://github\.com/diogel-io/bancwr/\.github/workflows/release-image\.yml@refs/(heads/master|tags/v[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?)$'
gh attestation verify "oci://$IMAGE" -R diogel-io/bancwr \
  --cert-oidc-issuer https://token.actions.githubusercontent.com \
  --cert-identity-regex '^https://github\.com/diogel-io/bancwr/\.github/workflows/release-image\.yml@refs/(heads/master|tags/v[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?)$'
gh attestation verify "oci://$IMAGE" -R diogel-io/bancwr \
  --cert-oidc-issuer https://token.actions.githubusercontent.com \
  --cert-identity-regex '^https://github\.com/diogel-io/bancwr/\.github/workflows/release-image\.yml@refs/(heads/master|tags/v[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?)$' \
  --predicate-type https://spdx.dev/Document/v2.3
```

Do the same for `bancwr-diogel-frontend`. [docs/releasing.md](docs/releasing.md#verifying-an-image)
explains each check, and how to pin `compose.yaml` to the digest you verified.

## Running the Environment

For local development without Podman, see [Developing in RustRover](#developing-in-rustrover).

1. Create a `.env` file from the example:
   ```bash
   cp .env.example .env
   ```
2. Edit `.env` and set:
   - `BANCWR_ADMIN_PUBKEY`, your own npub (see [The first administrator](#the-first-administrator));
   - `BANCWR_PROXY_SECRET` and `NUXT_SESSION_PASSWORD`, each from `openssl rand -hex 32`;
   - `NUXT_SITE_ORIGIN`, the `https://` address you will open Bancwr on (see [HTTPS](#https)).

   `podman compose` refuses to start without `BANCWR_PROXY_SECRET`, `NUXT_SESSION_PASSWORD` or
   `NUXT_SITE_ORIGIN`. `BANCWR_ADMIN_PUBKEY` is optional: without it, the first key to sign in is told how to
   become the first administrator.

   NIP-46 is on by default (`NIP46_ENABLED`; set it to `false` to turn it off). After you sign in,
   choose the bunker's relays under **Config**, **Bunker relays**, or set `NIP46_RELAYS` to fix them
   in `.env` instead (see [Connecting apps](#connecting-apps-nip-46)).
3. Create the root credential and the backup passphrase, and import the bunker's key, once. The key is encrypted at rest and
   is never set in `.env`: follow [A new installation](docs/operating.md#a-new-installation). Until
   it is imported the bunker runs locked, signs nothing, and its health check says why. Upgrading
   from 0.1.0, follow [Migrating from 0.1.0](docs/operating.md#migrating-from-010) instead.
4. (Optional) Ensure the Podman socket is running (required for `podman compose`):
   ```bash
   systemctl --user enable --now podman.socket
   ```
5. Start the environment:
   ```bash
   podman compose up -d
   ```

   Before the first release, the `0.1.0` images that `compose.yaml` pins do not exist yet, so this
   fails to pull them. Until `v0.1.0`, run trunk instead with a local `compose.override.yaml`
   beside `compose.yaml`, which compose reads automatically. Leave `compose.yaml` itself as it is:
   each release PR bumps its pins.

   ```yaml
   services:
     bunker:
       image: ghcr.io/diogel-io/bancwr-diogel-backend:edge
     frontend:
       image: ghcr.io/diogel-io/bancwr-diogel-frontend:edge
   ```

   Once both `0.1.0` images are published to GHCR (`podman pull` of each succeeds), delete
   `compose.override.yaml` and run `podman compose up -d` again.
   While the override is there, compose keeps running the unreleased `edge` images.

The frontend reaches the bunker over the compose network at `http://bunker:3000`, set as
`NUXT_API_BASE` on the frontend service in `compose.yaml`. If you run the frontend image outside
compose, set `NUXT_API_BASE` to the bunker's address yourself; it defaults to
`http://localhost:3000`, which is the frontend's own port inside the container.

### Reaching the bunker

`compose.yaml` does not publish the bunker's port: only the frontend reaches it, over the compose
network. To check its health from the host:

```bash
podman exec bancwr-bunker bunker healthcheck
```

The images are distroless (#16): no shell, package manager, curl or npm, so `podman exec … sh` does
not work. To debug, run the matching `:debug-nonroot` base for a busybox shell, or temporarily
change the `FROM` line in the Dockerfile to it.

The API behind it only answers requests the frontend has signed with `BANCWR_PROXY_SECRET`, naming
the signed-in key, and checks that key's role in the vault each time. The bunker does not start
without the secret. There is no `POST /sign`: it signed any event for anyone who could reach the
port. The only route that signs on request is an administrator's, as one of the bunker's
identities, for its profile, follows, relays and profile image uploads (#150).

### Signing in

Open Bancwr at `NUXT_SITE_ORIGIN` and sign in with a key registered in the vault, through either:

- a Nostr browser extension (NIP-07), or
- a remote signer (NIP-46), by pasting its `bunker://` connection string.

Before anything is signed, Bancwr shows the key your signer chose and asks you to continue as it
(#70). Extensions decide which key signs, and some, such as Porwr, keep using the key a site first
connected with whichever is selected: to sign in with another, disconnect Bancwr's address in the
extension's connected sites first.

There is no field for an nsec: Bancwr never asks for a private key. A key that signs in but is not
registered sees a page with its npub, to send to an administrator. Signing out ends the session
everywhere it was copied. A session lasts 12 hours, and restarting the frontend keeps it (#100).

### Connecting apps (NIP-46)

With `NIP46_ENABLED=true`, Nostr apps can use the bunker as a remote signer. None can until an
administrator issues it a single-use connection token naming the member it is for, or a signer issues
one for themselves (#142), with the event kinds
it may sign, and whether it may encrypt and decrypt messages (NIP-44 or NIP-04, #97); every app
signs, encrypts and decrypts as the bunker's key, never as the member's. An app allowed to decrypt
can read every encrypted message sent to the brand, and each decrypt is recorded. A token can also
give the connection a lifetime, from 1 hour to 90 days in the console (#149), after which the app
is refused and the connection is marked expired (#98); without one it lasts until revoked. Connections are kept
across restarts and can be revoked. See "Connecting an app" in
[`backend/README.md`](backend/README.md#connecting-an-app-53).

For an app that writes articles, **Long-form posting** grants what it needs to publish, keep private
drafts and upload media. See "Apps for long-form writing" in
[`docs/operating.md`](docs/operating.md#apps-for-long-form-writing).

An app that shows its own `nostrconnect://` code instead of asking for a `bunker://` string is
connected from the **Connections** page (#148): paste the code, check what the app says it is and
asks for, choose the identity and what it may do, and confirm. The same rules apply as for a token,
and the app's own list only pre-fills the form. While it is connected, the bunker also listens on
the relays the app chose, for that app only. See "Connecting an app from its nostrconnect:// code"
in [`backend/README.md`](backend/README.md#connecting-an-app-from-its-nostrconnect-code-148).

Each connection is rate limited (#101), so a runaway bot or a compromised app cannot sign or decrypt
without limit. By default an app may make 60 signing and encryption requests a minute, with a burst
of 20; past that it is told to wait, the refusal is logged at most once a minute, and the dashboard
counts refusals. An administrator can choose a tighter or looser limit when issuing the token, from
10 to 600 a minute in the console. See "Rate limits" in
[`backend/README.md`](backend/README.md#rate-limits-101).

Some kinds can need approval before the bunker signs them (#102): a bot or a member drafts a note,
and it waits under **Approvals**, with a preview, until an administrator, or a lead of the
department it signs for (#147), approves or rejects it. The app is told either way, and every step is in the audit log. A request
nobody decides times out after 30 minutes by default, and nothing is signed. The preview shows
hidden and direction-changing characters as markers such as `[U+202E]`, with a warning, so the text
you approve reads as it will be signed (#156). See "Approval before
signing" in [`backend/README.md`](backend/README.md#approval-before-signing-102).

Apps reach the bunker through its relays, which every `bunker://` string carries. After the first
start, an administrator chooses them on the **Config** page under **Bunker relays**: from a search
of known relays (NIP-66 reports from relay monitors) or by address, between one and six, and two or
more is advised. They are kept in the bunker's database, never published to Nostr, and apply at
once, without a restart. `NIP46_RELAYS`, when set, overrides them: the bunker then uses that list
and the Config page shows it read-only. See "Bunker relays" in
[`backend/README.md`](backend/README.md#bunker-relays-78). These are not members' own relay lists,
which each member edits on the **Relays** page.

### HTTPS

Sign-in needs HTTPS. The session cookie is `Secure`, so browsers only send it over HTTPS, or to
`http://localhost`. The frontend refuses to start if `NUXT_SITE_ORIGIN` is plain `http://` anywhere
else, and `compose.yaml` publishes it on `127.0.0.1:3001` only.

Put a TLS reverse proxy in front. With [Caddy](https://caddyserver.com/), which obtains and renews
certificates itself:

```caddy
bancwr.example {
    reverse_proxy 127.0.0.1:3001
}
```

On a LAN without a public name, `tls internal` in that block makes Caddy use its own certificate
authority, which each browser then has to trust. Set `NUXT_SITE_ORIGIN` to exactly the address in
the browser's address bar, such as `https://bancwr.example`: sign-in events name it, and a mismatch
is refused. For development on one machine, `NUXT_SITE_ORIGIN=http://localhost:3001` works without
TLS.

### Upgrading: the data directory

Both containers run as UID 65532, not root (#16). If you ran the bunker before this change, its
`./data` directory belongs to root inside the container, and the bunker can no longer write its
database. Hand it over once, before starting the new image:

```bash
podman unshare chown -R 65532:65532 ./data
```

With Docker instead of rootless Podman:

```bash
sudo chown -R 65532:65532 ./data
```

A new installation needs the same step before the first start.

### Upgrading: sessions (#100)

Live sign-in sessions are kept in `./sessions`, so restarting or upgrading the frontend no longer
signs everyone out. The frontend runs as UID 65532 and refuses to start if it cannot write there,
with a message saying so. Create the directory and hand it over once, before starting the new
image:

```bash
mkdir -p -m 700 sessions
podman unshare chown 65532:65532 sessions
```

With Docker instead of rootless Podman:

```bash
mkdir -p -m 700 sessions
sudo chown 65532:65532 sessions
```

Everyone signs in once more after this upgrade, because the sessions of the old version were in
its memory. The directory holds one small file per session, named by a hash of its id, never the
id itself. It is not part of backups and needs none: emptying it only signs everyone out (see
[Sign-in sessions](docs/operating.md#sign-in-sessions)).

### Upgrading: rate limits (#101)

Connected apps are rate limited from this version. Apps connected before the upgrade keep working,
limited to the default of 60 signing and encryption requests a minute with a burst of 20. An app
that needs more, such as a bulk poster, needs a new token issued with a higher limit.

### Upgrading: member proof (#151)

From this version each bunker checks every member's own sign-in itself, rather than trusting the
console to say who is calling (**member proof**, `BANCWR_MEMBER_PROOF`, on by default). The console
passes the member's one signed sign-in event to each bunker, which starts a session of its own for
them, so nothing changes for a member: it is the same single signature. What the upgrade needs:

- **Upgrade the console and the bunker together.** An older console sends no member session, so a
  bunker with member proof refuses every member. Compose upgrades both at once. If you run them
  apart, set `BANCWR_MEMBER_PROOF=off` on the bunker until both are upgraded, then remove it.
- **Everyone signs in again once.** Sessions from before the upgrade hold no bunker session, so the
  console ends them.
- **Outside compose, set `BANCWR_CONSOLE_URL`** on the bunker to the console's origin: the bunker
  won't start with member proof on without it. Compose already sets it from `NUXT_SITE_ORIGIN`.

### Several bunkers (#151)

One console can manage several bunkers, each a separate process with its own data, root credential,
backup passphrase and proxy secret, so a key that must not share another's fate, such as a company
root, lives in a bunker of its own. Members sign in once; the console's pages show every bunker's
identities, connections, held requests and logs together, with the bunker named beside each
identity, and the header's health is the worst of them. With one bunker, nothing about bunkers
appears. `compose.several-bunkers.yaml` adds a second bunker beside `compose.yaml`:

```bash
podman compose -f compose.yaml -f compose.several-bunkers.yaml up -d
```

[Running several bunkers](docs/operating.md#running-several-bunkers) covers creating its files,
importing its key, backing each one up, and keeping each bunker's files apart.

### More than one identity (#103)

One bunker can sign as several Nostr keys, for an agency, a brand with several accounts, or a
company with one account per department. The key imported first is the **primary**. An
administrator adds another under **Config**, **Identities**, **Create identity**, giving only a
label: the bunker generates the key itself, encrypts it, and can sign as it at once, without a
restart. The key is never shown, so take a backup after creating one (#146). To use a key you
already have, add it on the host with

```bash
podman compose run --rm -e BUNKER_NSEC_FILE=/run/secrets/brand_b bunker import-key --add --label "Brand B"
```

then restart the bunker. Each identity is encrypted under the same root credential and travels in
backups. Under **Config**, **Identities** lists them, and a connection token is issued for one of
them, which its app then signs as.

Each identity is a **department** (#147): its members are the team members who may sign as it, and
a person can be in any number of departments. **Departments** lists them. On a member's team page,
**Departments** sets their role in each: not in it, a member, or its **lead**. A lead runs their
department day to day, without being an administrator:

- they add existing team members to it, register new people's keys into it as signers, and remove
  its members, or themselves;
- they issue and revoke its connections for any of its members, with approval kinds, and approve or
  reject its held requests, their own included;
- they edit its identity's profile, follows and relays, rename it, create a new identity, which
  starts a department they lead, and retire their own department's identity.

A lead can't act on another department, change anyone's role, remove anyone from the bunker, or
read the logs, metrics, relays or configuration. Only administrators appoint and remove leads.
Administrators may sign as every identity, and have every lead's powers in every department.

An identity can instead be **administrator only**, such as the company root: it belongs to no
department, nobody can be granted it, and only administrators sign as it, manage its connections
and approve its requests. Mark one on **Departments** once nobody is in it, or with
`bunker import-key --admin-only` (the primary) or `--add --admin-only` (another identity).
An administrator can **Retire** an identity other than the primary: its apps are disconnected, its
key is destroyed, and its signatures stay in the log.
An administrator edits each identity's own Nostr account from **Config**, **Identities**:
**Profile**, **Follows** and **Relays** open the same pages as the member's own, named "Editing
Sales" for the Sales identity. The bunker signs each change as the identity, and the signing log
records it under the administrator, with Console as the app (#150). Changes are published to the
identity's own NIP-65 relays and the profile relays, as for a member's own, not the bunker's relays.
With only one identity and no leads, a member's **Departments**, the choice of identity and the
identity names on connections and in the log do not appear, and there is nothing to retire, but
**Profile**, **Follows** and **Relays** do, for that identity. Until a second identity is added or a
first lead is appointed, everyone on the team may sign as it. From then on its grants decide, for
good: a member taken out of its department does not get it back when the last lead steps down. An
administrator only identity is used by administrators alone. See "More than one identity" in
[`backend/README.md`](backend/README.md#more-than-one-identity-103).

### The key and backups

The bunker's key is encrypted at rest (#94). `bunker backup` writes an encrypted archive of the
database and the key file while the bunker runs, and `bunker restore` puts one back on a clean host
and revokes every connected app (#95). [docs/operating.md](docs/operating.md) explains how to:

- create the root credential and import the key, or migrate a 0.1.0 bunker's plain key;
- what the bunker does when it cannot unlock its key, and where it says why;
- take backups, by hand or daily with a systemd timer or cron;
- restore one, and what a restore keeps and revokes;
- export the signing log and audit events, and set how long they are kept.

### The audit trail

The bunker records every signature, and every change to who may sign: tokens issued and revoked,
apps connected and disconnected, team changes, the bunker relays and the retention policy (#96).
It also records every decrypt an app asks for, with whose message it was but not what it said
(#97).
Administrators page through signatures under **Logs**, export everything between two dates as CSV
or JSON Lines, and set a retention policy under **Config**. By default nothing is deleted. Signers
cannot export. See [docs/operating.md](docs/operating.md#the-signing-log-and-audit-events).

### Roles

Only keys registered with the bunker can use it, each with one of two roles (#77, #143), stored as
`administrator` and `signer` and shown as Admin and Signer:

| Role | Can |
|------|-----|
| Admin | Everything: the dashboard with metrics and activity, Team (add and remove members, and change their roles), Config (including the bunker relays and log retention), Logs (including the export), and everything a signer can do. |
| Signer | A dashboard with the bunker's health, their connected apps and their own recent signatures; their profile, follows and relays; their connected apps (NIP-46), including issuing connection tokens for themselves, as the identities they are granted and without approval kinds (#142). |

A signer who leads a department (#147) can also do what "More than one identity" lists for a lead,
for that department only, and opens **Departments**. The team list shows "Lead of Sales" beside
their role.

Each member's profile page is for administrators only. A lead reads the team list to add people to
their department, but changes nobody's role. An administrator changes a
member's role from **Team** in one step. Both roles sign, so a role change keeps the apps connected
for the member. The last administrator cannot be demoted, just as they cannot be removed.

The API's route-by-role table is in [`backend/README.md`](backend/README.md#access-by-role-77).

### The first administrator

Only an administrator can register keys, so the first one comes from the environment:

- Set `BANCWR_ADMIN_PUBKEY` to your own npub (or hex). It must not be the bunker's key; the bunker
  refuses to start if it is, or if the value is not a valid key.
- At startup, if no administrator is registered, the bunker registers that key as an administrator,
  or promotes it if it is already a member, and logs which.
- Once any administrator exists it does nothing: it never re-adds a key you have removed, and never
  demotes anyone. You can leave it set, but it is tidier to remove it once you have signed in.

Without it, and with no administrator registered, the bunker logs a warning at every start, and
its health shows `administrator` as a warning (#74). Anyone who signs in with their own key is told
the bunker has no administrator yet and how to make that key the first: set `BANCWR_ADMIN_PUBKEY`
to the npub the page shows, restart the bunker, and sign in again.

#### Why not the bunker's key?

The bunker's own key can never sign in or be registered, as an administrator or
anything else. The bunker signs for other people over NIP-46, so anyone it signs for could get it
to sign a Bancwr login and act as that key. Signing in with it would also mean putting the server's
signing key into a browser extension. The rule is rule 10 of the sign-in decision record.

Keys are stored in hex and shown as npubs. Upgrading from a version before this change migrates
existing members at startup: the roles `admin` and `viewer` become `administrator` and `user` (and
then, since #77, `user` becomes `signer`: see below), and pubkeys are stored in hex. If the same key was registered twice, once as an npub and once as hex,
the older registration is kept and the other is removed; the log names both.

### Upgrading: two roles (#143)

Version 0.1.1 removes the third role, `viewer`. At the first start of the new version, every
viewer becomes a signer, and the log names each one. A former viewer then has a signer's pages:
their own profile, follows, relays, connected apps and approvals, and they can issue a connection
token for themselves (#142). They hold no connections until a token is issued. If someone should
not have that, remove them before you upgrade.

The team list and member profiles are now for administrators only. A script that adds or changes
members through `POST /api/bunker/team` or `PATCH /api/bunker/team/:id` must send `administrator`
or `signer`: `viewer` is now refused with `400`. A role change no longer revokes anything, because
both roles sign.

### Upgrading: roles (#77)

The role values changed from `administrator`, `user` and `signer` to `administrator`, `signer` and
`viewer`. Members are migrated once, at the first start of the new version, least privilege first:

- `user` becomes `signer`, keeping their pages and connected apps;
- the old `signer` becomes `viewer`, and loses their NIP-46 connections and unused connection
  tokens, which are revoked (reason `role_changed`);
- `administrator` is unchanged.

The log names every member whose role changed and every connection revoked. A script that adds
members through `POST /api/bunker/team` must send `signer` where it sent `user`: `user` is now
refused with `400`.

## Developing in RustRover

This runs the Rust backend on port 3000 and the Nuxt frontend on port 3001 as local processes, with
no Podman. Its settings, database and keys live under `backend/` and `frontend/`. The `.env` at the
repository root is only for compose: neither process reads it here.

### 1. Install the tools

- **Rust**, through [rustup](https://rustup.rs). `rust-toolchain.toml` selects the stable toolchain.
- **Node.js 24**, the version in `frontend/.nvmrc`.
- **pnpm**, at the version pinned in `frontend/package.json`. Run `corepack enable` once and
  Corepack uses that version inside `frontend/`.
- **OpenSSL**, to generate the secrets below.

Then install the frontend's packages, from the repository root:

```bash
cd frontend
pnpm install
```

### 2. Open the project

1. Open the repository root in RustRover, not `backend/`, so that it finds the shared run
   configurations in `.run/`.
2. If the Cargo tool window (**View**, **Tool Windows**, **Cargo**) does not list `bunker`,
   right-click `backend/Cargo.toml` in the project tree and select **Attach Cargo Project**.
3. In **Settings**, **Rust**, check that a toolchain version is shown. If it says N/A, set the
   toolchain location, usually `~/.cargo/bin`.
4. In **Settings**, **Languages & Frameworks**, **JavaScript Runtime**, select Node.js 24.
5. In **Run**, **Edit Configurations**, open **Run Frontend** and check its package manager. The
   shared configuration expects pnpm at `~/.local/share/pnpm/bin/pnpm`; if yours is elsewhere,
   select the path that `command -v pnpm` prints.

### 3. Create the settings files

Git ignores both files. If you already have them, edit them rather than starting again.

`backend/.env`:

```dotenv
BUNKER_PORT=3000
DATABASE_PATH=./data/bancwr.db
BANCWR_ROOT_KEY_FILE=./secrets/bancwr_root_key
BANCWR_CONSOLE_URL=http://localhost:3001
BANCWR_ADMIN_PUBKEY=<the npub you will sign in with>
BANCWR_PROXY_SECRET=<a value from openssl rand -hex 32>
```

`frontend/.env`:

```dotenv
NUXT_SITE_ORIGIN=http://localhost:3001
NUXT_PROXY_SECRET=<the same value as BANCWR_PROXY_SECRET>
NUXT_SESSION_PASSWORD=<a different value from openssl rand -hex 32>
```

Leave out the angle brackets. `BANCWR_ADMIN_PUBKEY` is your own npub, never the bunker's (see
[The first administrator](#the-first-administrator)). Paths in `backend/.env` are relative to
`backend/`, where the run configurations start the bunker.

NIP-46 is off unless `backend/.env` sets `NIP46_ENABLED=true`, which you need to connect apps. You
can then choose the relays on the Config page.

Keep real secrets out of the `.env.example` files, which are committed.

### 4. Create the bunker's key, once

If `backend/data/bunker-key.enc` already exists, skip this step and keep the
`backend/secrets/bancwr_root_key` that belongs to it.

From the repository root, create the root credential and a new throwaway key for development, then
import the key:

```bash
cd backend
mkdir -p -m 700 secrets data
[ -e secrets/bancwr_root_key ] || (umask 077; openssl rand -hex 32 > secrets/bancwr_root_key)
(umask 077; openssl rand -hex 32 > secrets/bunker_nsec)
BUNKER_NSEC_FILE=secrets/bunker_nsec cargo run -- import-key
```

To use a key you already have, put its nsec in `secrets/bunker_nsec` instead of generating one.

When it prints "Imported the bunker's key", delete the plain copy:

```bash
rm secrets/bunker_nsec
```

**Delete only `bunker_nsec`.** The bunker reads `bancwr_root_key` at every start, and nothing else can
decrypt its key. Never set `BUNKER_NSEC` or `BUNKER_NSEC_FILE` in `backend/.env` or a run
configuration: the bunker stays locked while either is set.

### 5. Run it

1. Start **Run Backend**. The first build takes a while. Wait for `Key decrypted` in its log.
2. Start **Run Frontend**.
3. Open <http://localhost:3000/health>, which should answer `{"status":"ok"}`.
4. Open <http://localhost:3001> and sign in with the key you set as `BANCWR_ADMIN_PUBKEY`.

**Run Dev All** starts both in one window. It needs `cargo` on the `PATH` RustRover was started
with, which a desktop launcher may not provide (see the table below).

Restart the backend after changing `backend/.env`, and the frontend after changing `frontend/.env`.
Restarting the frontend signs you out, unless `frontend/.env` sets
`NUXT_SESSION_STORE_DIR=.data/sessions`.

To debug the backend, set a breakpoint and start **Run Backend** with **Debug**. The other shared
configurations are **Test Backend**, **Test Frontend**, **Test Frontend E2E**, **Lint Frontend**,
**Typecheck Frontend** and **Build Frontend**.

### If it does not work

| What you see | What to do |
|--------------|------------|
| Sign-in fails with 503, "The bunker "main" can't be reached" | Open <http://localhost:3000/health>. If nothing answers, the backend is not running: read its log. If it answers, check that the two proxy secrets match, then restart both. |
| `cargo: not found` from **Run Dev All** | Use **Run Backend** and **Run Frontend** instead, or start RustRover from a terminal where `cargo --version` works. |
| The backend stops, naming `BANCWR_PROXY_SECRET` or `BANCWR_CONSOLE_URL` | Set it in `backend/.env`, as in step 3. |
| "The bunker is locked", root credential file cannot be read | Put the original `bancwr_root_key` back in `backend/secrets/`. A new one cannot decrypt the existing key. |
| "The bunker is locked", the plain key is still configured | Remove `BUNKER_NSEC` and `BUNKER_NSEC_FILE` from `backend/.env` and the run configuration. |
| "No administrator is registered" | Set `BANCWR_ADMIN_PUBKEY` in `backend/.env`, not in the root `.env`, and restart the backend. |
| 401 from `/api/auth/session` in the browser console | Nothing: it is expected before you sign in. |

## Known limits

These are true of the code on `master`. The [threat model](docs/threat-model.md#5-known-limits-and-accepted-risks)
lists them all, with what each one means.

- The bunker's key is encrypted at rest, but whoever controls the host can read both the key file
  and the root credential, or the bunker's memory, and so the key.
- A restore brings back members removed and roles lowered since the backup. It revokes every
  connected app and unused token, but the team needs checking by hand
  ([docs/operating.md](docs/operating.md#what-a-restore-keeps-and-what-it-revokes)).
- Only one frontend instance is supported: live sessions are kept in its `./sessions` directory,
  which two instances cannot share (#100).
- An app allowed to decrypt can read every encrypted message sent to the brand's key, from anyone.
  It cannot be limited to particular senders, though each decrypt is recorded.
- Every identity a bunker holds is protected by the same root credential, in the same process: whoever
  controls the host has them all (#103). Run separate bunkers for keys that must not share that fate.
- A key the bunker generates exists only in its database and backups, and can't be exported. Lose
  the database, every backup or the root credential, and that identity is gone for good (#146).
- The primary identity can't be retired or replaced.
- A compromised console can act as each member who signs in while it is compromised, on every bunker
  they belong to, until those sessions end, 12 hours after sign-in, or they sign out (#151). It
  can't act as a member who doesn't sign in, unless a bunker runs with `BANCWR_MEMBER_PROOF=off`.

## Security

To report a vulnerability, use GitHub private vulnerability reporting on the repository's
[Security tab](https://github.com/diogel-io/bancwr/security), or email support@threenine.co.uk with
"Bancwr security" in the subject. Do not open a public issue. [SECURITY.md](SECURITY.md) has the
details. What Bancwr protects, its trust boundaries and its known limits are in the
[threat model](docs/threat-model.md).

## Licence

Bancwr is released under the [MIT License](LICENSE).
