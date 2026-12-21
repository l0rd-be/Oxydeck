# Development stack

Two ways to run Oxydeck against download clients while working on it. Both are for development only: every port
listens on 127.0.0.1, and the secret key is a throwaway one that `dev/run.sh` writes to `dev/.secret-key` (ignored by
Git).

| | Demo | Compose |
|---|---|---|
| Command | `dev/run.sh demo` | `dev/run.sh compose` |
| SABnzbd and qBittorrent | fake, in memory, from `examples/mock.rs` | real, `linuxserver/sabnzbd` and `linuxserver/qbittorrent` |
| Oxydeck | `cargo run`, on http://127.0.0.1:8080 | built from the `Dockerfile`, on http://127.0.0.1:8090 |
| Needs | Rust | Docker Compose or podman-compose |
| Good for | most changes, fast to start, nothing to set up | checking against the real APIs |

## Demo

```sh
dev/run.sh demo
```

It starts the fake servers, then Oxydeck from source with its database in `data/dev`. Open http://127.0.0.1:8080, create
the admin account, then add:

| Software | Address | Username | API key or password |
|---|---|---|---|
| SABnzbd | `http://127.0.0.1:8085` | | `demo-sab` |
| qBittorrent | `http://127.0.0.1:8086` | `demo` | `demo-qbit` |

What the fake servers do is described in [docs/development.md](../docs/development.md#demo-with-fake-servers). `OXYDECK_AUTH=none dev/run.sh demo`
skips signing in; any other `OXYDECK_…` variable passes through as well. Ctrl-C stops both.

## Compose

```sh
dev/run.sh compose     # build and start, in the background
dev/run.sh down        # stop, keeping the volumes
docker compose -f dev/docker-compose.yml down -v    # stop and delete every volume
```

`dev/run.sh` uses `docker compose`, else `podman-compose`, else `podman compose`. Podman alone is not enough:
`podman compose` needs one of the first two installed.

| Service | From the host | From Oxydeck | Volumes |
|---|---|---|---|
| Oxydeck | http://127.0.0.1:8090 | | `oxydeck-data` |
| SABnzbd 5.2.0 | http://127.0.0.1:8095 | `http://sabnzbd:8080` | `sabnzbd-config`, `sabnzbd-downloads`, `sabnzbd-incomplete` |
| qBittorrent 5.3.1 | http://127.0.0.1:8096 | `http://qbittorrent:8080` | `qbittorrent-config`, `qbittorrent-downloads` |

The image tags are pinned; change them in `dev/docker-compose.yml`. Volumes survive `down`, so the settings below are
needed once.

### SABnzbd

1. Open http://127.0.0.1:8095. On first start, SABnzbd shows its setup wizard; a Usenet server is not needed for
   Oxydeck to connect
2. Copy the API key from Config, General, under Security. Use the API key, not the NZB key
3. In Config, Special, add `sabnzbd` to `host_whitelist`, save, and restart SABnzbd. Without it, SABnzbd refuses
   requests sent to the name `sabnzbd`, which is how Oxydeck reaches it

### qBittorrent

1. Read the temporary password from the logs: `docker compose -f dev/docker-compose.yml logs qbittorrent`, the line
   "A temporary password is provided for this session". The username is `admin`
2. Sign in at http://127.0.0.1:8096 and set a password of your own in Tools, Options, Web UI. The temporary one changes
   at every restart

### Oxydeck

Open http://127.0.0.1:8090, create the admin account, then add the instances with the addresses of the "From Oxydeck"
column, and the API key or the username and password above.

Oxydeck here runs the image from the `Dockerfile`, so a code change needs `dev/run.sh compose` again to rebuild. For
quick changes, the demo is faster: a debug build reads `assets/` again at each request.
