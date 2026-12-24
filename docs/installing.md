# Installing Bancwr

One command installs Bancwr on a server, creates every secret it needs, starts it and checks that
it works. Each organisation installs its own Bancwr, with its own administrators, keys and data.
Nothing is shared between two installations, even on one server.

## What you need

- A Linux server (x86-64) with [Podman](https://podman.io) or Docker, and its compose command.
- Your own Nostr public key (npub), which becomes the first administrator. You sign in with it
  through a browser extension or a remote signer. Bancwr never asks for your private key (nsec).
- For anyone else to use it, a domain name pointed at the server and a reverse proxy that provides
  HTTPS. To try Bancwr on your own machine you need neither.

## Install

Get a release, as [the README](../README.md#install) shows, then run this in its folder:

```bash
./setup.sh --admin npub1... --origin https://bancwr.example
```

Leave out both options and it asks for them. For a trial on your own machine, leave out `--origin`
and Bancwr runs at `http://localhost:3001`.

It finishes by listing what is left for you to do:

1. **Set up HTTPS.** Point your reverse proxy at `127.0.0.1:3001`. The command prints the whole
   configuration for [Caddy](https://caddyserver.com), which gets its own certificates.
2. **Copy 3 files off the server**, each to a different place: the root credential, the backup
   passphrase and the first backup. If the server is lost, these are the only way to get the
   bunker's key back. See [Keep copies somewhere else](operating.md#keep-copies-somewhere-else).
3. **Sign in and choose relays.** Open the address, sign in with the administrator's key, and
   choose the bunker's relays under **Config**. Apps can't reach the bunker until you do.

`./setup.sh check` says at any time whether the installation works, and what is wrong if it
doesn't. `./setup.sh --help` lists every option.

## What it does

- Writes `.env`, readable only by you, with the address, the administrator and 2 random secrets.
  The console and the bunker both read the same proxy secret from it, so the two can't differ.
- Runs `bunker init` in a container with no network, which creates the root credential, the backup
  passphrase and the bunker's key. The key is generated there and written only in encrypted form, so
  there is no plain copy to delete afterwards.
- Hands the data and the secrets to the user the containers run as, without needing `sudo`.
- Starts the containers, checks that the key unlocks and that the console reaches the bunker, and
  takes a first backup.

It never prints a secret, and never replaces a secret or a key that exists. If it finds the bunker's
key without its root credential, or a database without its key, it stops and says which file to put
back, because a new one can't take its place.

## Change something later

Run it again with the option to change. Everything else stays as it is:

```bash
./setup.sh --origin https://keys.bancwr.example
```

`--admin` sets the first administrator only. Once someone is an administrator, manage the others on
the **Team** page. For the optional settings listed in `.env.example`, edit `.env` and run
`./setup.sh` again.

## Upgrade

Take a backup, as [Backing up the bunker](operating.md#backing-up-the-bunker) shows, then move to
the new release's files and run the command again:

```bash
git fetch --depth 1 origin tag v0.4.0
git checkout v0.4.0
./setup.sh
```

Use the version you are upgrading to. Read its
[release notes](https://github.com/diogel-io/bancwr/releases) first.

## Use a key you already have

```bash
./setup.sh --admin npub1... --origin https://bancwr.example --import-key
```

It asks for the key without showing it. The key goes straight into the encrypted key file and is
never written anywhere else. To read it from a password manager instead, pipe it in: `--import-key`
reads standard input. Never put a key in the command itself.

## Several organisations on one server

Give each its own folder, name, port and address:

```bash
cd /srv/acme/bancwr
./setup.sh --admin npub1... --origin https://acme.example --name acme --port 3001

cd /srv/widgets/bancwr
./setup.sh --admin npub1... --origin https://widgets.example --name widgets --port 3002
```

The name replaces `bancwr` in the container names, so the first bunker is `acme-bunker`. Use it
wherever another page here says `bancwr-bunker`. Whoever controls the server can still reach every
installation on it, so use separate servers for organisations that must not trust the same host.

## If an AI agent installs it

The command is made to be run by an agent as well as a person:

- It asks nothing when it isn't run from a terminal. A missing option is an error that names it.
- It is safe to run again after any failure, and running it twice changes nothing.
- It exits with 0 when Bancwr is running and has passed its checks, 1 when something failed, and 2
  when the command was wrong. The reason is on standard error.
- Its output holds no secrets, so it is safe in a transcript.

Give the agent the administrator's npub and the address, and nothing secret. An agent doing this
should:

- never ask for, or accept, an nsec. If the organisation has a key to import, a person runs
  `./setup.sh --import-key` themselves;
- never read or print `.env` or anything in `secrets/`, `data/` or `backups/`. `./setup.sh check`
  says what is wrong without them;
- never delete `secrets/` or `data/` to get past an error. The error says what to do;
- pass on the list of what is left for a person, above all copying the 3 files off the server.

## Before you trust the images

Release images are signed. To check the signature before you install, follow
[Verifying an image](releasing.md#verifying-an-image).
