# Development

- Running Oxydeck while working on it, with fake or real download clients: [dev/README.md](../dev/README.md)
- Checks, code style, translations and pull requests: [CONTRIBUTING.md](../CONTRIBUTING.md)
- What a source file is for: the `//!` comment at its top

## Texts and languages

Code, comments and logs are in English. A displayed text is written in English inside `t!` or `msg!`; the same English
phrase with two meanings takes a context, `"[[item]] Pause"`, never shown. A text with a number is written
`tn!(n, "{0} file|{0} files", n)`: two forms, three in Czech, Polish and Ukrainian, following the CLDR rules. Scripts hold
no text: they read the `data-text-*` attributes of `base.html`.

Changing a text or adding a language is described in [CONTRIBUTING.md](../CONTRIBUTING.md#texts-and-translations).

## Version shown

The version shown is the Git tag, given at build time by `OXYDECK_VERSION`, with or without "v". Without it, it is a
development version: "0.1.0-dev (5823d61)", or "0.1.0-dev" when Git or `.git` is missing, as in the image build.

With an empty `repository` in `Cargo.toml`, Oxydeck shows no GitHub logo and does not look for its own new versions.

## Building the image

```sh
docker build \
  --build-arg OXYDECK_VERSION=$(git describe --tags --exact-match 2>/dev/null) \
  --build-arg REVISION=$(git rev-parse --short HEAD) \
  --build-arg CREATED=$(date -u +%Y-%m-%dT%H:%M:%SZ) \
  -t oxydeck:local .
```

With Podman: `podman build --format docker --ulimit nofile=65536:65536`. Without the first option the `HEALTHCHECK` is
lost; without the second, zig may run out of open files in rootless mode (`ProcessFdQuotaExceeded`).

For another architecture, add `--platform linux/arm64`: the build stage cross-compiles, without emulation.

| Target | Content |
|---|---|
| default | the Oxydeck image |
| `binary` | the bare binary: `--target binary --output type=local,dest=dist` |
| `mock` | the fake SABnzbd and qBittorrent of the demo |

### Demo in containers

The fake servers only listen on 127.0.0.1, so they share Oxydeck's network through a pod:

```sh
podman build --ulimit nofile=65536:65536 --target mock -t oxydeck-mock .
podman pod create --name oxydeck-demo -p 127.0.0.1:18080:8080
podman run -d --pod oxydeck-demo oxydeck-mock
podman run -d --pod oxydeck-demo --read-only --cap-drop ALL \
  -v oxydeck-demo:/data \
  -e OXYDECK_SECRET_KEY=$(podman run --rm oxydeck:local gen-key) \
  -e OXYDECK_PUBLIC_URL=http://localhost:18080 \
  oxydeck:local
```

Open http://localhost:18080, create the account, then add the two instances of the
[demo](../dev/README.md#demo). To remove everything: `podman pod rm -f oxydeck-demo && podman volume rm oxydeck-demo`.

## Security checks

```sh
trivy image oxydeck:local
trivy fs --scanners vuln Cargo.lock
cargo deny check
gitleaks git --redact
helm lint --strict charts/oxydeck --set secret.secretKey=x
trivy config --helm-set secret.secretKey=x charts/oxydeck
```

Scan both the image and `Cargo.lock`: the binary does not list its crates, so the image scan only sees the base image.
Trivy reports KSV-0125 on the chart because ghcr.io is not in its default list of trusted registries.

## Releasing

Each workflow of `.github/workflows/` says what it does in the comment at its top. A release is a tag that
`release.yml` builds and publishes:

1. Write the new version everywhere it appears:
   - `version` in `Cargo.toml`
   - `version` and `appVersion` in `charts/oxydeck/Chart.yaml`
   - the commands of `README.md`, `docs/deployment.md` and `charts/oxydeck/README.md`
2. Run `cargo test`: it also refreshes `Cargo.lock`, which carries the version. The release builds with `--locked`
   and fails on a stale one
3. Commit these files and bring the commit to `main`
4. Tag that commit and push the tag:

   ```sh
   git tag vX.Y.Z
   git push origin vX.Y.Z
   ```

The workflow refuses a tag that differs from `Cargo.toml`. A tag such as `vX.Y.Z-rc.1` makes a pre-release.

New packages on GHCR are private: after the first release, make the image and the chart public in their package
settings.

What could come next is in [the ideas](https://github.com/l0rd-be/Oxydeck/issues?q=is%3Aissue+label%3Aenhancement); nothing there is promised.
