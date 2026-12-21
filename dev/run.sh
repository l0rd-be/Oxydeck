#!/usr/bin/env bash
# Starts a development setup of Oxydeck. Two choices:
#   dev/run.sh demo      fake SABnzbd and qBittorrent (cargo run --example mock), then Oxydeck from source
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
    OXYDECK_SECRET_KEY_FILE="$key" \
    OXYDECK_DATA_DIR="${OXYDECK_DATA_DIR:-./data/dev}" \
    OXYDECK_LISTEN="${OXYDECK_LISTEN:-127.0.0.1:8080}" \
    OXYDECK_PUBLIC_URL="${OXYDECK_PUBLIC_URL:-http://127.0.0.1:8080}" \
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
