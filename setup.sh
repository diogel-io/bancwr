#!/bin/sh
# Installs and configures Bancwr with Podman or Docker: ./setup.sh --help
#
# Safe to run again: it fills in what is missing, applies the options given, and never replaces a
# secret or a key. It never prints one either. See docs/installing.md.
set -eu

CONTAINER_UID=65532 # The user both images run as.
DEFAULT_NAME=bancwr
DEFAULT_PORT=3001

usage() {
  cat <<'EOF'
Usage:
  ./setup.sh --admin <npub> --origin <url> [options]   Install, or change an installation
  ./setup.sh check                                     Say whether this installation works
  ./setup.sh dev --admin <npub>                        Prepare local development, without containers

Options:
  --admin <npub>     The first administrator: your own public key. Never an nsec.
  --origin <url>     The address people open Bancwr on, such as https://bancwr.example.
                     http:// works only for localhost. Default: http://localhost:3001
  --name <name>      Names the containers. Give each installation on one host its own.
                     Default: bancwr
  --port <port>      The local port your TLS reverse proxy forwards to. Default: 3001
  --import-key       Use a key you already have. It is read from standard input, or asked for
                     without being shown. Default: the bunker generates a new key.
  --engine <engine>  podman or docker. Default: whichever is installed, Podman first.
  --no-start         Prepare everything, but don't start the containers.
  -h, --help         Show this help.

Without --admin or --origin, a terminal is asked for them. Anything else that runs this script
gets an error instead of a question.

Exit status: 0 it worked, 1 something failed, 2 the command was wrong.
EOF
}

say() { printf '%s\n' "$*"; }
die() {
  printf 'Error: %s\n' "$*" >&2
  exit 1
}
misuse() {
  printf 'Error: %s\nRun ./setup.sh --help for the options.\n' "$*" >&2
  exit 2
}

# --- Settings files -----------------------------------------------------------------------------
# Read as text, never sourced, so nothing in them runs. Values are written with the shell's own
# printf, so a secret is never an argument that other users could see in the process list.

get_setting() { # file name
  [ -f "$1" ] || return 0
  sed -n "s/^$2=//p" "$1" | tail -n 1 | tr -d "\"'\r"
}

set_setting() { # file name value
  new="$1.new.$$"
  (
    umask 077
    {
      if [ -f "$1" ]; then
        while IFS= read -r line || [ -n "$line" ]; do
          case $line in
            "$2="*) ;;
            *) printf '%s\n' "$line" ;;
          esac
        done <"$1"
      fi
      printf '%s=%s\n' "$2" "$3"
    } >"$new"
  ) || die "could not write $1."
  mv -f "$new" "$1"
}

random_hex() { od -An -N32 -tx1 /dev/urandom | tr -d ' \n'; }

# Creates a secret of 32 random bytes where there is none.
ensure_secret() { # file name
  current=$(get_setting "$1" "$2")
  if [ -z "$current" ]; then
    value=$(random_hex)
    [ "${#value}" -eq 64 ] || die "could not read random bytes from /dev/urandom."
    set_setting "$1" "$2" "$value"
  elif [ "${#current}" -lt 32 ]; then
    die "$2 in $1 is shorter than 32 characters. Remove that line and run this again to generate one."
  fi
}

# --- Checking the options -----------------------------------------------------------------------

check_admin() {
  case $1 in
    nsec1*)
      misuse "--admin is a private key (nsec). Give the public key, which starts with npub1. That nsec may now be in your shell history: remove it there."
      ;;
    npub1*) [ "${#1}" -eq 63 ] || misuse "--admin is not a complete npub: it should be 63 characters, and this is ${#1}." ;;
    *) [ "${#1}" -eq 64 ] || misuse "--admin must be an npub, or a public key of 64 hexadecimal characters." ;;
  esac
  case $1 in *[!0-9a-zA-Z]*) misuse "--admin must be an npub, or a public key of 64 hexadecimal characters." ;; esac
}

# The origin as a browser sends it: lower case, no trailing slash, no default port.
clean_origin() {
  printf '%s' "$1" | tr '[:upper:]' '[:lower:]' | sed -e 's|/$||' -e 's|^\(https://.*\):443$|\1|' -e 's|^\(http://.*\):80$|\1|'
}

is_local() {
  case $1 in
    http://localhost | http://localhost:* | http://127.0.0.1 | http://127.0.0.1:*) return 0 ;;
    *) return 1 ;;
  esac
}

check_origin() {
  printf '%s\n' "$1" | grep -Eq '^https?://[a-z0-9]([a-z0-9.-]*[a-z0-9])?(:[0-9]{1,5})?$' ||
    misuse "--origin must be an address such as https://bancwr.example, with no path."
  case $1 in
    https://*) ;;
    *) is_local "$1" || misuse "--origin must start with https://. Browsers only keep people signed in over HTTPS, except on localhost." ;;
  esac
}

check_port() {
  case $1 in '' | *[!0-9]* | ??????*) misuse "--port must be a number from 1 to 65535." ;; esac
  { [ "$1" -ge 1 ] && [ "$1" -le 65535 ]; } || misuse "--port must be a number from 1 to 65535."
}

check_name() {
  printf '%s\n' "$1" | grep -Eq '^[a-z0-9][a-z0-9_-]{0,39}$' ||
    misuse "--name must be up to 40 lower-case letters, digits, hyphens or underscores."
}

ask() { # question default
  if [ -n "$2" ]; then printf '%s [%s]: ' "$1" "$2" >&2; else printf '%s: ' "$1" >&2; fi
  IFS= read -r answer || answer=
  printf '%s' "${answer:-$2}"
}

# --- Podman or Docker ---------------------------------------------------------------------------

engine_works() { "$1" compose version >/dev/null 2>&1 && "$1" info >/dev/null 2>&1; }

find_engine() {
  if [ -n "$engine" ]; then
    case $engine in podman | docker) ;; *) misuse "--engine must be podman or docker." ;; esac
    command -v "$engine" >/dev/null 2>&1 || die "$engine is not installed."
    engine_works "$engine" || die "$engine is installed but not usable. Check that '$engine info' and '$engine compose version' both work for this user."
    return
  fi
  for engine in podman docker; do
    if command -v "$engine" >/dev/null 2>&1 && engine_works "$engine"; then return; fi
  done
  die "no usable Podman or Docker found. Install one with its compose command, and check that 'podman info' or 'docker info' works for this user."
}

# The bunker's image, as compose will run it, with any override applied.
bunker_image() {
  "$engine" compose config 2>/dev/null |
    awk '/^  bunker:/ { inside = 1; next } /^ ? ?[^ ]/ { inside = 0 } inside && $1 == "image:" { print $2; exit }' |
    tr -d "\"'"
}

# `bunker init` in a throwaway container: root inside it, so that it can hand the files to the
# containers' user, with no network and only the rights that takes. Standard input is the key, with
# --import. The secrets are mounted with the shared SELinux label, as compose mounts them later
# without relabelling.
run_init() {
  "$engine" run --rm -i --network none --user 0:0 --read-only \
    --cap-drop ALL --cap-add CHOWN --cap-add DAC_OVERRIDE --cap-add FOWNER \
    --security-opt no-new-privileges \
    -v "$PWD/data:/data:Z" -v "$PWD/secrets:/secrets:z" -v "$PWD/sessions:/sessions:Z" \
    -e DATABASE_PATH=/data/bancwr.db \
    -e BANCWR_ROOT_KEY_FILE=/secrets/bancwr_root_key \
    -e BANCWR_BACKUP_KEY_FILE=/secrets/bancwr_backup_key \
    "$image" init --uid "$CONTAINER_UID" --sessions /sessions "$@"
}

bunker_health() { "$engine" exec "$name-bunker" bunker healthcheck 2>&1; }

# Asks the console for a sign-in challenge, as a browser does. It can only include one from the
# bunker if it reaches the bunker and they share the proxy secret, so this proves both.
console_health() {
  # shellcheck disable=SC2016 # JavaScript, not shell.
  "$engine" exec "$name-frontend" /nodejs/bin/node -e '
    fetch("http://127.0.0.1:3000/api/auth/challenge", { method: "POST" })
      .then(r => r.json())
      .then(b => process.exit(b.proofs && b.proofs.length ? 0 : 3))
      .catch(() => process.exit(4))' >/dev/null 2>&1
}

# Waits up to about a minute for both containers, then says what is wrong, if anything.
wait_until_healthy() {
  tries=$1
  while :; do
    if reason=$(bunker_health); then
      status=0
      console_health || status=$?
      [ "$status" -ne 0 ] || return 0
      # Without member proof the bunker has no challenge to give, so an answer is all there is.
      if [ "$status" -eq 3 ] && [ "$(get_setting .env BANCWR_MEMBER_PROOF)" = off ]; then return 0; fi
      if [ "$status" -eq 3 ]; then
        reason="the console is running but the bunker refuses it or can't be reached. Restart both with: $engine compose up -d --force-recreate"
      else
        reason="the console is not answering. See why with: $engine logs $name-frontend"
      fi
    else
      reason="the bunker is not ready: $reason
See why with: $engine logs $name-bunker"
    fi
    tries=$((tries - 1))
    [ "$tries" -gt 0 ] || return 1
    sleep 2
  done
}

# --- Commands -----------------------------------------------------------------------------------

load_identity() {
  name=$(get_setting .env BANCWR_NAME)
  name=${name:-$DEFAULT_NAME}
  origin=$(get_setting .env NUXT_SITE_ORIGIN)
}

public_check() {
  command -v curl >/dev/null 2>&1 || return 0
  if curl -fsS -m 10 -o /dev/null "$origin/api/version" 2>/dev/null; then
    say "ok    $origin answers"
  else
    say "todo  $origin doesn't answer from this host yet. Check its DNS and your reverse proxy."
    return 1
  fi
}

cmd_check() {
  [ -f .env ] || die "there is no installation here: .env is missing. Run ./setup.sh first."
  load_identity
  find_engine
  if wait_until_healthy 1; then
    say "ok    the bunker is running and its key is unlocked"
    say "ok    the console reaches the bunker"
  else
    die "$reason"
  fi
  public_check || exit 1
}

import_from_terminal() {
  say "Paste the bunker's key (nsec or hex). It will not be shown."
  saved=$(stty -g)
  trap 'stty "$saved"; exit 1' INT TERM HUP
  stty -echo
  IFS= read -r secret || secret=
  stty "$saved"
  trap - INT TERM HUP
}

# Runs `bunker init` ($1, run_init or dev_init) with the administrator's key and the key to import.
initialise() {
  runner=$1
  if [ -n "$admin" ]; then set -- --admin "$admin"; else set --; fi
  if [ "$import" -eq 0 ]; then
    "$runner" "$@" </dev/null
  elif [ -t 0 ]; then
    import_from_terminal
    printf '%s\n' "$secret" | "$runner" "$@" --import
  else
    "$runner" "$@" --import
  fi
}

cmd_install() {
  [ -f compose.yaml ] || die "compose.yaml is not beside this script."
  fresh=0
  [ -f .env ] || fresh=1

  # What .env already says, unless an option replaces it. The example's placeholders are not set.
  [ -n "$admin" ] || admin=$(get_setting .env BANCWR_ADMIN_PUBKEY)
  [ "$admin" != npub1... ] || admin=
  current_origin=$(get_setting .env NUXT_SITE_ORIGIN)
  [ "$current_origin" != https://bancwr.example ] || current_origin=
  name_given=$name
  [ -n "$name" ] || name=$(get_setting .env BANCWR_NAME)
  name=${name:-$DEFAULT_NAME}
  port_given=$port
  [ -n "$port" ] || port=$(get_setting .env BANCWR_PORT)

  # An installation that has run before may have had it removed, which the README suggests.
  if [ -z "$admin" ] && { [ "$fresh" -eq 1 ] || [ ! -d data ]; }; then
    [ -t 0 ] || misuse "--admin is required: the npub of the person who will manage Bancwr."
    admin=$(ask "Administrator's npub (your own public key)" "")
    check_admin "$admin"
  fi
  [ -z "$admin" ] || check_admin "$admin"
  origin=${origin:-$current_origin}
  if [ -z "$origin" ]; then
    origin="http://localhost:${port:-$DEFAULT_PORT}"
    if [ -t 0 ]; then
      origin=$(ask "Address people will open Bancwr on" "$origin")
    else
      say "No --origin given, so Bancwr will only work on this machine, at $origin."
    fi
  fi
  origin=$(clean_origin "$origin")
  check_origin "$origin"
  # On localhost the browser uses the published port itself, so the two must agree.
  if is_local "$origin"; then
    local_port=$(printf '%s\n' "$origin" | sed -n 's|^http://[^:]*:\([0-9]*\)$|\1|p')
    local_port=${local_port:-80}
    [ -z "$port_given" ] || [ "$port_given" = "$local_port" ] ||
      misuse "--port $port_given and --origin $origin disagree. On localhost they must use the same port."
    port=$local_port
  fi
  port=${port:-$DEFAULT_PORT}
  check_port "$port"
  check_name "$name"

  find_engine
  say "Using $engine. Setting up \"$name\" at $origin."

  if [ "$fresh" -eq 1 ]; then
    (
      umask 077
      say "# Written by setup.sh. .env.example lists every setting. Holds secrets: never commit or share it." >.env
    )
  fi
  chmod 600 .env
  [ -z "$admin" ] || set_setting .env BANCWR_ADMIN_PUBKEY "$admin"
  set_setting .env NUXT_SITE_ORIGIN "$origin"
  set_setting .env BANCWR_PORT "$port"
  set_setting .env BANCWR_NAME "$name"
  # Keeps two installations on one host apart, even from folders with the same name. Left alone on
  # an installation made before this script, whose containers belong to the folder's project.
  if [ "$fresh" -eq 1 ] || [ -n "$name_given" ]; then
    set_setting .env COMPOSE_PROJECT_NAME "$name"
  fi
  ensure_secret .env BANCWR_PROXY_SECRET
  ensure_secret .env NUXT_SESSION_PASSWORD

  mkdir -p -m 700 data secrets sessions backups
  image=$(bunker_image)
  [ -n "$image" ] || die "compose.yaml can't be read. See why with: $engine compose config --quiet"
  "$engine" image inspect "$image" >/dev/null 2>&1 || "$engine" pull "$image" ||
    die "could not download $image."

  status=0
  made=$(initialise run_init 2>&1) || status=$?
  npub=$(printf '%s\n' "$made" | sed -n 's/^Public key: //p')
  if [ "$status" -ne 0 ] || [ -z "$npub" ]; then
    case $made in
      *"Could not set up the bunker:"*) ;;
      # 125 to 127 are the engine's own failures. Otherwise the bunker ran and didn't know `init`.
      *) [ "$status" -ge 125 ] || die "$image is older than this script and can't be set up by it. Use setup.sh and compose.yaml from the same release: https://github.com/diogel-io/bancwr/releases" ;;
    esac
    printf '%s\n' "$made" >&2
    exit 1
  fi
  printf '%s\n' "$made"

  if [ "$start" -eq 0 ]; then
    say ""
    say "Ready. Start it with: $engine compose up -d"
    return
  fi

  "$engine" compose up -d || die "the containers did not start."
  say "Waiting for Bancwr to be ready..."
  wait_until_healthy 30 || die "$reason"

  case $made in
    *"Bunker key: created"*) first_backup ;;
  esac
  next_steps
}

# A new key exists nowhere else, so there is an archive of it from the start.
first_backup() {
  archive="backups/$name-first.bcwr"
  [ ! -e "$archive" ] || archive="backups/$name-first-$(date +%Y%m%d%H%M%S).bcwr"
  if (umask 077 && "$engine" exec "$name-bunker" bunker backup >"$archive.part" 2>/dev/null); then
    mv "$archive.part" "$archive"
  else
    rm -f "$archive.part"
    archive=
    say "Warning: the first backup failed. Take one by hand: see docs/operating.md." >&2
  fi
}

next_steps() {
  say ""
  say "Bancwr is running."
  say "  Address:     $origin"
  say "  Bunker npub: $npub"
  say ""
  say "What is left for a person to do:"
  step=1
  if ! is_local "$origin"; then
    say "  $step. Point your TLS reverse proxy at 127.0.0.1:$port. With Caddy, that is all of its config:"
    say "       ${origin#https://} {"
    say "           reverse_proxy 127.0.0.1:$port"
    say "       }"
    step=$((step + 1))
  fi
  case $made in
    *": created"*)
      say "  $step. Copy these off this host, each to a different place. Losing them loses the bunker's key:"
      say "       secrets/bancwr_root_key     unlocks the key"
      say "       secrets/bancwr_backup_key   opens backups"
      if [ -n "${archive:-}" ]; then say "       $archive"; fi
      say "     The first two are readable only with $([ "$engine" = podman ] && echo "podman unshare" || echo sudo). Don't paste them into a chat or an AI agent."
      step=$((step + 1))
      ;;
  esac
  say "  $step. Open $origin, sign in with the administrator's key, and choose the bunker's relays"
  say "     under Config."
  say ""
  say "Check it at any time with: ./setup.sh check"
}

# Local development: the settings each process reads from its own folder, with the same proxy
# secret in both, and the bunker's secrets and key under backend/.
cmd_dev() {
  back=backend/.env
  front=frontend/.env
  [ -f backend/Cargo.toml ] || die "run this from a clone of the repository."
  PATH="$PATH:$HOME/.cargo/bin"
  command -v cargo >/dev/null 2>&1 || die "cargo is not installed. Install Rust from https://rustup.rs."

  [ -n "$admin" ] || admin=$(get_setting $back BANCWR_ADMIN_PUBKEY)
  if [ -z "$admin" ]; then
    [ -t 0 ] || misuse "--admin is required: the npub you will sign in with."
    admin=$(ask "The npub you will sign in with" "")
  fi
  check_admin "$admin"

  set_setting $back BANCWR_ADMIN_PUBKEY "$admin"
  default_setting $back BUNKER_PORT 3000
  default_setting $back DATABASE_PATH ./data/bancwr.db
  default_setting $back BANCWR_ROOT_KEY_FILE ./secrets/bancwr_root_key
  default_setting $back BANCWR_BACKUP_KEY_FILE ./secrets/bancwr_backup_key
  default_setting $back NIP46_ENABLED true
  default_setting $front NUXT_SITE_ORIGIN http://localhost:3001
  set_setting $back BANCWR_CONSOLE_URL "$(get_setting $front NUXT_SITE_ORIGIN)"
  ensure_secret $back BANCWR_PROXY_SECRET
  # The bunker's copy wins, so the two can't differ.
  set_setting $front NUXT_PROXY_SECRET "$(get_setting $back BANCWR_PROXY_SECRET)"
  ensure_secret $front NUXT_SESSION_PASSWORD

  mkdir -p backend/data backend/secrets
  chmod 700 backend/data backend/secrets
  say "Building the bunker. The first build takes a few minutes."
  (cd backend && cargo build --quiet --locked) || die "the bunker did not build."
  initialise dev_init || exit 1
  say ""
  say "Ready. From frontend/, run: pnpm install && pnpm dev:all"
  say "Then open $(get_setting $front NUXT_SITE_ORIGIN) and sign in with the administrator's key."
}

default_setting() { # file name value
  [ -n "$(get_setting "$1" "$2")" ] || set_setting "$1" "$2" "$3"
}

dev_init() { (cd backend && cargo run --quiet --locked -- init "$@"); }

# --- Options ------------------------------------------------------------------------------------

command=install
admin=
origin=
name=
port=
engine=
import=0
start=1

case ${1:-} in
  check | dev)
    command=$1
    shift
    ;;
esac
while [ $# -gt 0 ]; do
  option=$1
  case $option in
    --admin=* | --origin=* | --name=* | --port=* | --engine=*)
      value=${option#*=}
      option=${option%%=*}
      ;;
    --admin | --origin | --name | --port | --engine)
      [ $# -ge 2 ] || misuse "$option needs a value."
      value=$2
      shift
      ;;
    --import-key | --no-start) value=given ;;
    -h | --help)
      usage
      exit 0
      ;;
    # Never echoed in full: a key pasted by mistake would end up in a log.
    *) misuse "unknown option: $(printf '%.12s' "$option")" ;;
  esac
  [ -n "$value" ] || misuse "$option needs a value."
  case $option in
    --admin) admin=$value ;;
    --origin) origin=$value ;;
    --name) name=$value ;;
    --port) port=$value ;;
    --engine) engine=$value ;;
    --import-key) import=1 ;;
    --no-start) start=0 ;;
  esac
  shift
done

cd "$(dirname "$0")"
case $command in
  install) cmd_install ;;
  check) cmd_check ;;
  dev) cmd_dev ;;
esac
