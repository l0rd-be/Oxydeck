<p align="center">
  <img src="docs/oxydeck-logo.svg" width="128" alt="Oxydeck logo">
</p>

<h1 align="center">Oxydeck</h1>

<p align="center">Lightweight self-hosted dashboard for SABnzbd and qBittorrent, written in Rust</p>

<p align="center">
  <a href="https://l0rd-be.github.io/Oxydeck/"><b>Website</b></a> · <a href="https://l0rd-be.github.io/Oxydeck/docs/">Documentation</a>
</p>

<p align="center">
  <a href="https://github.com/l0rd-be/Oxydeck/actions/workflows/ci.yml"><img src="https://github.com/l0rd-be/Oxydeck/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI"></a>
  <a href="https://github.com/l0rd-be/Oxydeck/releases/latest"><img src="https://img.shields.io/github/v/release/l0rd-be/Oxydeck?label=release&color=b7410e" alt="Latest release"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/licence-GPL--3.0--or--later-blue" alt="Licence: GPL-3.0-or-later"></a>
  <a href="https://github.com/l0rd-be/Oxydeck/pkgs/container/oxydeck"><img src="https://img.shields.io/badge/image-linux%2Famd64%20%7C%20linux%2Farm64-2496ED?logo=docker&logoColor=white" alt="Container image for linux/amd64 and linux/arm64"></a>
</p>

<p align="center">
  <a href="https://buymeacoffee.com/l0rd.be"><img src="https://img.shields.io/badge/Buy%20me%20a%20coffee-FFDD00?logo=buymeacoffee&logoColor=black&style=for-the-badge" alt="Buy me a coffee"></a>
</p>

<p align="center">
  <img src="docs/screenshots/demo-dark.webp" alt="Signing in to Oxydeck, then the dashboard with its instances and their speed chart, a search in the indexers, a result sent to qBittorrent, and that torrent moved to the top with the priority gauge">
</p>

Oxydeck watches several SABnzbd and qBittorrent instances on one page: speed, free space, time left, queue and
history. It searches your indexers, and can add, pause, limit, reorder, delete or retry downloads, with local accounts or
OpenID Connect sign-in.
It is one Rust binary with its pages, styles and scripts built in, and a SQLite database next to it.

## Features

- SABnzbd and qBittorrent 4 or 5, as many instances of each as needed
- Live speeds, charts, queue, history and disk space
- Search of all your indexers through Prowlarr and Jackett, with the results sent to the instance you choose
- Every torrent of qBittorrent, with its ratio and its trackers; those that are stuck can be woken up automatically
- Add by link or file, pause, limit, reorder, delete and retry
- Local accounts and OpenID Connect sign-in, with three roles
- Notifications by webhook (ntfy, Discord, Gotify, Home Assistant) or in the browser
- Twelve languages, light and dark themes, and pages made for phones too

## Demo

To only look around, the [demo in containers](dev/README.md#demo-in-containers) starts Oxydeck with a fake SABnzbd and a
fake qBittorrent already set.
From a clone of this repository:

```sh
docker compose -f dev/demo-compose.yml up -d
```

## Quick start

```sh
docker run --rm ghcr.io/l0rd-be/oxydeck:0.3.5 gen-key > oxydeck-key && chmod 644 oxydeck-key
docker run -d --name oxydeck -p 8080:8080 -v oxydeck-data:/data \
  -v ./oxydeck-key:/run/secrets/oxydeck-key:ro -e OXYDECK_SECRET_KEY_FILE=/run/secrets/oxydeck-key \
  ghcr.io/l0rd-be/oxydeck:0.3.5
```

Open `http://localhost:8080` and create the admin account.

- The image is published with each release, from 0.1.0 on
- The container runs as another user than you, so the key file has to be readable by others: keep it in a folder only
  you can open, and [back it up with the database](docs/configuration.md#data-and-backup)
- For another address, HTTPS, the hardened command or Kubernetes, see [Deploying Oxydeck](docs/deployment.md)

## Documentation

| Page | Contents |
|---|---|
| [Deploying](docs/deployment.md) | container, build from source |
| [Helm chart](charts/oxydeck/README.md) | Kubernetes |
| [Configuration](docs/configuration.md) | environment variables, backup, health check |
| [Using Oxydeck](docs/usage.md) | first run, limits, search of the indexers, notifications, known limitations |
| [Accounts and sign-in](docs/accounts.md) | roles, OpenID Connect |
| [Security](docs/security.md) | what is protected, and what is left to you |
| [Development](docs/development.md) | texts, image build, releases |
| [Development stack](dev/README.md) | demo with fake servers, compose with real ones |
| [Ideas](https://github.com/l0rd-be/Oxydeck/issues?q=is%3Aissue+label%3Aenhancement) | what could come next |

## Contributing

Issues and pull requests are welcome: start with [CONTRIBUTING.md](CONTRIBUTING.md). To report a vulnerability, see
[SECURITY.md](SECURITY.md).

If Oxydeck is useful to you, you can [buy me a coffee](https://buymeacoffee.com/l0rd.be).

## License

[GPL-3.0-or-later](LICENSE). Bundled fonts, icons and scripts keep their own licenses:
[third-party components](docs/third-party.md).
