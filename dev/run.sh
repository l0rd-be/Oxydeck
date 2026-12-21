#!/usr/bin/env bash
# Starts a development setup of Oxydeck. Two choices:
#   dev/run.sh demo      fake SABnzbd and qBittorrent (cargo run --example mock), then Oxydeck from source,
#                        with an admin (demo / demo) and the two instances already set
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
    target/debug/examples/mock &
    mock=$!
    trap 'kill "$mock" 2>/dev/null || true' EXIT
    echo "Fake servers: SABnzbd on http://127.0.0.1:8085 (API key demo-sab), qBittorrent on http://127.0.0.1:8086 (demo / demo-qbit)"
    url="${OXYDECK_PUBLIC_URL:-http://127.0.0.1:8080}"
    # An admin fixed by the environment, demo / demo, unless the caller chose its own or no sign-in at all.
    if [ -z "${OXYDECK_AUTH:-}${OXYDECK_ADMIN_USER:-}" ]; then
      cargo build
      export OXYDECK_ADMIN_USER=demo
      OXYDECK_ADMIN_PASSWORD_HASH=$(target/debug/oxydeck hash-password demo)
      export OXYDECK_ADMIN_PASSWORD_HASH
      echo "Oxydeck on $url: sign in with demo / demo, the two fake instances are added for you"
    fi
    # Once Oxydeck answers, add the two fake instances, unless they are there from an earlier run.
    (
      jar=$(mktemp)
      trap 'rm -f "$jar"' EXIT
      post() { curl -fsS -o /dev/null -b "$jar" -c "$jar" -H "Origin: $url" "$@"; }
      for _ in $(seq 60); do curl -fsS -o /dev/null "$url/healthz" 2>/dev/null && break; sleep 1; done
      post "$url/login" -d username=demo -d password=demo 2>/dev/null || true
      grep -q 127.0.0.1:8085 <<<"$(curl -fsS -b "$jar" "$url/instances")" && exit
      post "$url/instances" -d kind=sabnzbd -d name=SABnzbd -d base_url=http://127.0.0.1:8085 -d secret=demo-sab -d enabled=on
      post "$url/instances" -d kind=qbittorrent -d name=qBittorrent -d base_url=http://127.0.0.1:8086 \
        -d username=demo -d secret=demo-qbit -d enabled=on
    ) &
    OXYDECK_SECRET_KEY_FILE="$key" \
    OXYDECK_DATA_DIR="${OXYDECK_DATA_DIR:-./data/dev}" \
    OXYDECK_LISTEN="${OXYDECK_LISTEN:-127.0.0.1:8080}" \
    OXYDECK_PUBLIC_URL="$url" \
    OXYDECK_DEMO_RELEASE="${OXYDECK_DEMO_RELEASE:-}" \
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
