#!/usr/bin/env bash
# Runs setup.sh as an operator would, against real containers: a new installation in an empty
# folder, a second one beside it on the same host, running it again, changing the address, importing
# a key, and the mistakes it must refuse. Needs both images already in the engine:
#
#   BACKEND_IMAGE=bancwr-backend:ci FRONTEND_IMAGE=bancwr-frontend:ci bash .github/scripts/test-setup.sh
#
# ENGINE is docker (the default) or podman. Uses ports 3911 and 3912.
set -euo pipefail

root=$(cd "$(dirname "$0")/../.." && pwd)
backend=${BACKEND_IMAGE:?the bunker image to test}
frontend=${FRONTEND_IMAGE:?the console image to test}
engine=${ENGINE:-docker}
id="setuptest$$"
work=$(mktemp -d)
admin=npub180cvv07tjdrrgpa0j7j7tmnyl2yr6yr7l8j4s3evf6u64th6gkwsyjh6w6
failures=0

cleanup() {
  for dir in "${work}"/*/; do
    (cd "${dir}" && [[ -f .env ]] && "${engine}" compose down -t 1 >/dev/null 2>&1) || true
  done
  # The containers' user owns what is inside, so it is removed as root in a container's terms.
  if [[ ${engine} == podman ]]; then podman unshare rm -rf "${work}"; else rm -rf "${work}" 2>/dev/null || sudo rm -rf "${work}"; fi
}
trap cleanup EXIT

ok() { echo "ok   $1"; }
fail() {
  echo "FAIL $1"
  failures=$((failures + 1))
}
check() { # name command...
  local name=$1
  shift
  if "$@"; then ok "${name}"; else fail "${name}"; fi
}

folder() { # name: a folder holding only what an operator needs
  mkdir "${work}/$1"
  cp "${root}/setup.sh" "${root}/compose.yaml" "${work}/$1/"
  printf 'services:\n  bunker:\n    image: %s\n  frontend:\n    image: %s\n' "${backend}" "${frontend}" >"${work}/$1/compose.override.yaml"
}
setup() { # folder options...
  local dir=$1
  shift
  "${work}/${dir}/setup.sh" "$@" --engine "${engine}" >"${work}/${dir}.log" 2>&1 </dev/null
}
status_of() { local s=0; "$@" || s=$?; echo "${s}"; }
as_root() { if [[ ${engine} == podman ]]; then podman unshare "$@"; elif [[ $(id -u) -eq 0 ]]; then "$@"; else sudo "$@"; fi; }
npub_in() { sed -n 's/^Public key: //p' "${work}/$1.log"; }
setting() { sed -n "s/^$2=//p" "${work}/$1/.env"; }

# --- A new installation
folder one
if setup one --admin "${admin}" --origin "http://localhost:3911" --name "${id}one"; then
  ok "a new installation starts and passes its checks"
else
  fail "a new installation starts and passes its checks"
  cat "${work}/one.log"
  exit 1
fi
first=$(npub_in one)
check "it reports the bunker's npub" test -n "${first}"
check "it takes a first backup" test -s "${work}/one/backups/${id}one-first.bcwr"
check "check passes" setup one check
check ".env is private" test "$(stat -c %a "${work}/one/.env")" = 600
for name in bancwr_root_key bancwr_backup_key; do
  secret=$(as_root cat "${work}/one/secrets/${name}")
  check "${name} is read-only to the containers' user" test "$(as_root stat -c %a:%u "${work}/one/secrets/${name}")" = "400:65532"
  if grep -qF "${secret}" "${work}/one.log" "${work}/one/.env"; then fail "${name} is never printed or put in .env"; else ok "${name} is never printed or put in .env"; fi
done
setup one --admin "${admin}"
for name in BANCWR_PROXY_SECRET NUXT_SESSION_PASSWORD; do
  if grep -qF "$(setting one "${name}")" "${work}/one.log"; then fail "${name} is never printed"; else ok "${name} is never printed"; fi
done

# --- Again, and changed
before=$(as_root sha256sum "${work}/one/secrets/bancwr_root_key" "${work}/one/secrets/bancwr_backup_key" "${work}/one/data/bunker-key.enc"; setting one BANCWR_PROXY_SECRET; setting one NUXT_SESSION_PASSWORD)
check "it can be run again with no options" setup one
check "the key is the same" test "$(npub_in one)" = "${first}"
echo "NUXT_PUBLIC_BLOSSOM_SERVER=https://blossom.example" >>"${work}/one/.env"
check "the address can be changed" setup one --origin https://Bancwr.Example/ --port 3911
check "the address is stored as browsers send it" test "$(setting one NUXT_SITE_ORIGIN)" = https://bancwr.example
check "the reverse proxy's configuration is shown" grep -q 'reverse_proxy 127.0.0.1:3911' "${work}/one.log"
check "other settings are kept" test "$(setting one NUXT_PUBLIC_BLOSSOM_SERVER)" = https://blossom.example
after=$(as_root sha256sum "${work}/one/secrets/bancwr_root_key" "${work}/one/secrets/bancwr_backup_key" "${work}/one/data/bunker-key.enc"; setting one BANCWR_PROXY_SECRET; setting one NUXT_SESSION_PASSWORD)
check "no secret or key was replaced" test "${before}" = "${after}"

sed -i '/^BANCWR_ADMIN_PUBKEY=/d' "${work}/one/.env"
check "it runs without the administrator once there is one" setup one

# --- Another organisation on the same host, with a key it already has
folder two
key=$(od -An -N32 -tx1 /dev/urandom | tr -d ' \n')
if printf '%s\n' "${key}" | "${work}/two/setup.sh" --admin "${admin}" --origin http://localhost:3912 --name "${id}two" --import-key --engine "${engine}" >"${work}/two.log" 2>&1; then
  ok "a second installation runs beside the first, with an imported key"
else
  fail "a second installation runs beside the first, with an imported key"
  cat "${work}/two.log"
fi
if as_root grep -rqF "${key}" "${work}/two" "${work}/two.log"; then fail "the imported key is nowhere in plain text"; else ok "the imported key is nowhere in plain text"; fi
check "the first still works" test "$("${engine}" exec "${id}one-bunker" bunker healthcheck >/dev/null && echo up)" = up
check "they have different keys" test "$(npub_in two)" != "${first}"
check "they have different secrets" test "$(setting one BANCWR_PROXY_SECRET)" != "$(setting two BANCWR_PROXY_SECRET)"

# --- What went wrong is said, and nothing is made up
(cd "${work}/two" && "${engine}" compose stop -t 1 bunker >/dev/null 2>&1)
check "check fails while the bunker is stopped" test "$(status_of setup two check)" = 1
(cd "${work}/two" && "${engine}" compose down -t 1 >/dev/null 2>&1)
as_root mv "${work}/two/secrets/bancwr_root_key" "${work}/kept"
check "a lost root credential is refused" test "$(status_of setup two)" = 1
check "and explained" grep -q 'Put the original file back' "${work}/two.log"
check "and not replaced" test "$(as_root ls "${work}/two/secrets")" = bancwr_backup_key
as_root mv "${work}/kept" "${work}/two/secrets/bancwr_root_key"
check "putting it back repairs the installation" setup two

folder three
nsec="nsec1$(printf 'q%.0s' {1..58})"
check "a private key as the administrator is refused" test "$(status_of setup three --admin "${nsec}")" = 2
if grep -qF "${nsec}" "${work}/three.log"; then fail "and not repeated"; else ok "and not repeated"; fi
check "no administrator is refused without a terminal" test "$(status_of setup three)" = 2
check "http:// on a public name is refused" test "$(status_of setup three --admin "${admin}" --origin http://bancwr.example)" = 2
check "a path in the address is refused" test "$(status_of setup three --admin "${admin}" --origin https://bancwr.example/app)" = 2
check "a port that disagrees with localhost's is refused" test "$(status_of setup three --admin "${admin}" --origin http://localhost:3001 --port 3002)" = 2
check "refused options leave no files behind" test "$(find "${work}/three" -mindepth 1 | wc -l)" = 3
check "an npub with a typing mistake is refused" test "$(status_of setup three --admin "${admin%6}7" --name "${id}three" --no-start)" = 1
check "and leaves no secrets" test -z "$(as_root ls "${work}/three/secrets")"

if [[ ${failures} -gt 0 ]]; then
  echo "${failures} failed."
  exit 1
fi
echo "setup.sh works."
