# Development stack

Two ways to run Oxydeck against download clients while working on it. Both are for development only: every port
listens on 127.0.0.1, and the secret key is a throwaway one that `dev/run.sh` writes to `dev/.secret-key` (ignored by
Git).

| | Demo | Compose |
|---|---|---|
| Command | `dev/run.sh demo` | `dev/run.sh compose` |
| SABnzbd and qBittorrent | fake, in memory, from `examples/mock.rs` | real, `linuxserver/sabnzbd` and `linuxserver/qbittorrent` |
| Oxydeck | `cargo run`, on http://127.0.0.1:8080 | built from the `Dockerfile`, on http://127.0.0.1:8090 |
| Needs | Rust and a C toolchain | Docker Compose or podman-compose |
| Good for | most changes, fast to start, nothing to set up | checking against the real APIs |

What to install for each is listed in [CONTRIBUTING.md](../CONTRIBUTING.md#prerequisites).
To only look at Oxydeck, without Rust: the [demo in containers](#demo-in-containers).

## Demo

```sh
dev/run.sh demo
```

It starts the fake servers, then Oxydeck from source with its database in `data/dev`.
Open http://127.0.0.1:8080 and sign in with `demo` / `demo`: two fake SABnzbd, two fake qBittorrent,
two fake Prowlarr and two fake Jackett are already there. The last four find something for any search, except "nothing".
A search with "slow" in it takes 8 seconds.
The second Prowlarr only has NZBs.

The script sets that admin through the environment and adds the instances on the first run.
A restart keeps you signed in. To add one by hand:

| Software | Address | Username | API key or password |
|---|---|---|---|
| SABnzbd | `http://127.0.0.1:8085` or `http://127.0.0.1:8087` | | `demo-sab` |
| qBittorrent | `http://127.0.0.1:8086` or `http://127.0.0.1:8088` | `demo` | `demo-qbit` |
| Prowlarr, in Settings | `http://127.0.0.1:8089` or `http://127.0.0.1:8091` | | `demo-prowlarr` |
| Jackett, in Settings | `http://127.0.0.1:8094` or `http://127.0.0.1:8092` | | `demo-jackett` |

Six other accounts show the roles and the instances of each: `alice`, `bruno`, `chloe`, `david`, `emma` and `felix`. Their
passwords are random: `data/dev/demo-users` holds them.

`OXYDECK_AUTH=none dev/run.sh demo` skips signing in.
With `OXYDECK_ADMIN_USER` set, the script keeps your admin and adds no instance.
Any other `OXYDECK_…` variable passes through as well.
`OXYDECK_MOCK_PORT` moves the fake servers, for a second demo beside the first.
Ctrl-C stops both. A debug build reads `assets/` again at each request: a reload is enough after a CSS or script change.

The fake servers are `examples/mock.rs`, whose top comment says what they do. To try the error paths:

- A link or file containing `refused` is refused, and one failure in two can't be retried
- A SABnzbd download whose name contains `stuck` resists deletion
- The fake qBittorrent keeps 12 to 20 GB free: a disk size of 140 GB puts it under the warning threshold

## Demo in containers

The same demo without Rust and without a build: the images come from the releases.
It needs Docker Compose or podman-compose, and port 8080 free on 127.0.0.1.

```sh
docker compose -f dev/demo-compose.yml up -d
```

Open http://127.0.0.1:8080 and sign in with `demo` / `demo`: the four fake instances are there.
The file alone is enough, the repository does not have to be cloned.

To remove it, volumes included:

```sh
docker compose -f dev/demo-compose.yml down -v
```

Demo only: the password is public, so the port stays on 127.0.0.1.
The fake servers are the `oxydeck-mock` image, published with each release.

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
| SABnzbd | http://127.0.0.1:8095 | `http://sabnzbd:8080` | `sabnzbd-config`, `sabnzbd-downloads`, `sabnzbd-incomplete` |
| qBittorrent | http://127.0.0.1:8096 | `http://qbittorrent:8096` | `qbittorrent-config`, `qbittorrent-downloads` |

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
quick changes, the demo is faster.
