#!/usr/bin/env bash
# Starts a development setup of Oxydeck. Two choices:
#   dev/run.sh demo      fake SABnzbd, qBittorrent, Prowlarr and Jackett (cargo run --example mock), then Oxydeck from source,
#                        with an admin (demo / demo) and the four instances already set
#   dev/run.sh compose   real SABnzbd and qBittorrent in containers, with Oxydeck built from the Dockerfile
#   dev/run.sh down      stops the compose stack, keeping its volumes
# The demo keeps its database in data/dev, apart from any other: its key is the one made here.
# Development only: everything listens on 127.0.0.1, and the secret key is a throwaway one made here.
set -euo pipefail

cd "$(dirname "$0")/.."
key=dev/.secret-key

# A throwaway key, never committed (.gitignore): 32 random bytes in base64, as `oxydeck gen-key` prints.
if [ ! -s "$key" ]; then
  head -c 32 /dev/urandom | base64 > "$key"
  # Readable by all: the container runs as user 65532, and a compose secret keeps the file's own mode.
  chmod 644 "$key" 2>/dev/null || true
fi

compose() {
  if command -v docker >/dev/null 2>&1 && docker compose version >/dev/null 2>&1; then
    docker compose -f dev/docker-compose.yml "$@"
  elif command -v podman-compose >/dev/null 2>&1; then
    podman-compose -f dev/docker-compose.yml "$@"
  elif command -v podman >/dev/null 2>&1 && podman compose version >/dev/null 2>&1; then
    podman compose -f dev/docker-compose.yml "$@"
  else
    echo "No compose tool found: install Docker Compose or podman-compose, or use: dev/run.sh demo" >&2
    exit 1
  fi
}

case "${1:-demo}" in
  demo)
    cargo build --example mock
    # The first port of the fake servers, for a second demo beside this one: the others follow it.
    m="${OXYDECK_MOCK_PORT:-8085}"
    target/debug/examples/mock "$m" &
    mock=$!
    trap 'kill "$mock" 2>/dev/null || true' EXIT
    echo "Fake servers: SABnzbd on http://127.0.0.1:$m and $((m + 2)) (API key demo-sab), qBittorrent on http://127.0.0.1:$((m + 1)) and $((m + 3)) (demo / demo-qbit), Prowlarr on http://127.0.0.1:$((m + 4)) and $((m + 6)) (API key demo-prowlarr), Jackett on http://127.0.0.1:$((m + 9)) and $((m + 7)) (API key demo-jackett)"
    url="${OXYDECK_PUBLIC_URL:-http://127.0.0.1:8080}"
    # An admin fixed by the environment, demo / demo, unless the caller chose its own or no sign-in at all.
    if [ -z "${OXYDECK_AUTH:-}${OXYDECK_ADMIN_USER:-}" ]; then
      cargo build
      export OXYDECK_ADMIN_USER=demo
      # Kept from one run to the next: a session ends when the hash changes, and each one has its own salt.
      hash="${OXYDECK_DATA_DIR:-./data/dev}/demo-hash"
      mkdir -p "$(dirname "$hash")"
      [ -s "$hash" ] || target/debug/oxydeck hash-password demo > "$hash"
      OXYDECK_ADMIN_PASSWORD_HASH=$(cat "$hash")
      export OXYDECK_ADMIN_PASSWORD_HASH
      echo "Oxydeck on $url: sign in with demo / demo, the four fake instances are added for you"
    fi
    # Once Oxydeck answers, add the fake instances, each unless it is there from an earlier run.
    (
      jar=$(mktemp)
      trap 'rm -f "$jar"' EXIT
      post() { curl -fsS -o /dev/null -b "$jar" -c "$jar" -H "Origin: $url" "$@"; }
      for _ in $(seq 60); do curl -fsS -o /dev/null "$url/healthz" 2>/dev/null && break; sleep 1; done
      post "$url/login" -d username=demo -d password=demo 2>/dev/null || true
      there=$(curl -fsS -b "$jar" "$url/instances")
      add() {
        grep -q "127.0.0.1:$1" <<<"$there" || post "$url/instances" -d "base_url=http://127.0.0.1:$1" \
          -d "name=$2" -d "kind=$3" -d "secret=$4" -d username=demo -d enabled=on
      }
      add "$m" SABnzbd sabnzbd demo-sab
      add $((m + 1)) qBittorrent qbittorrent demo-qbit
      add $((m + 2)) "SABnzbd 2" sabnzbd demo-sab
      add $((m + 3)) "qBittorrent 2" qbittorrent demo-qbit
      there=$(curl -fsS -b "$jar" "$url/settings")
      index() {
        grep -q "127.0.0.1:$1" <<<"$there" || post "$url/settings/indexers" -d "url=http://127.0.0.1:$1" \
          -d "name=$2" -d "kind=$3" -d "key=$4"
      }
      index $((m + 4)) Prowlarr prowlarr demo-prowlarr
      index $((m + 9)) Jackett jackett demo-jackett
      index $((m + 6)) "Prowlarr 2" prowlarr demo-prowlarr
      index $((m + 7)) "Jackett 2" jackett demo-jackett
      # Accounts with various rights. Each password is random, and kept with the database, to sign in as them.
      there=$(curl -fsS -b "$jar" "$url/users" 2>/dev/null) || exit 0
      passwords="${OXYDECK_DATA_DIR:-./data/dev}/demo-users"
      ids=$(curl -fsS -b "$jar" "$url/instances" | sed -n 's|.*class="name" href="/instances/\([0-9]*\)">\([^<]*\)<.*|\1 \2|p')
      account() {
        local name=$1 role=$2 password rights=() id
        shift 2
        grep -q "data-name=\"$name\"" <<<"$there" && return
        for instance in "$@"; do
          id=$(awk -v name="$instance" '{ n = $0; sub(/^[0-9]+ /, "", n); if (n == name) { print $1; exit } }' <<<"$ids")
          [ -z "$id" ] || rights+=(-d "instances=$id")
        done
        password=$(head -c 12 /dev/urandom | base64 | tr '+/' '-_')
        post "$url/users" --data-urlencode "username=$name" --data-urlencode "password=$password" -d "role=$role" "${rights[@]}"
        (umask 077; sed -i "/^$name /d" "$passwords" 2>/dev/null || true; echo "$name $password" >> "$passwords")
      }
      account alice admin
      account bruno instance_admin SABnzbd qBittorrent
      account chloe instance_admin "qBittorrent 2"
      account david viewer SABnzbd "SABnzbd 2"
      account emma viewer qBittorrent
      account felix viewer
      echo "Other accounts, with their random passwords: $passwords"
    ) &
    # A made-up update, to see its note too: OXYDECK_DEMO_RELEASE= goes without.
    OXYDECK_SECRET_KEY_FILE="$key" \
    OXYDECK_DATA_DIR="${OXYDECK_DATA_DIR:-./data/dev}" \
    OXYDECK_LISTEN="${OXYDECK_LISTEN:-127.0.0.1:8080}" \
    OXYDECK_PUBLIC_URL="$url" \
    OXYDECK_DEMO_RELEASE="${OXYDECK_DEMO_RELEASE-9.9.9}" \
      cargo run
    ;;
  compose)
    compose up --build -d
    echo "Oxydeck http://127.0.0.1:8090, SABnzbd http://127.0.0.1:8095, qBittorrent http://127.0.0.1:8096: see dev/README.md"
    ;;
  down)
    compose down
    ;;
  *)
    echo "Usage: dev/run.sh [demo|compose|down]" >&2
    exit 2
    ;;
esac
