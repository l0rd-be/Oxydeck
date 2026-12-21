# Deploying Oxydeck

The container image on its own, the Helm chart on Kubernetes, or a build [from source](#from-source). The image and the
chart are published with each release:

- image: `ghcr.io/l0rd-be/oxydeck`, for linux/amd64 and linux/arm64
- chart: `oci://ghcr.io/l0rd-be/charts/oxydeck`

The Git tag is `v0.1.0`; the image and chart versions have no "v": `0.1.0`.

## Container

```sh
docker run --rm ghcr.io/l0rd-be/oxydeck:0.1.0 gen-key > oxydeck-key
chmod 644 oxydeck-key
docker run -d --name oxydeck -p 8080:8080 \
  --read-only --cap-drop ALL --security-opt no-new-privileges \
  -v oxydeck-data:/data \
  -v ./oxydeck-key:/run/secrets/oxydeck-key:ro \
  -e OXYDECK_SECRET_KEY_FILE=/run/secrets/oxydeck-key \
  -e OXYDECK_PUBLIC_URL=https://oxydeck.example.org \
  ghcr.io/l0rd-be/oxydeck:0.1.0
```

- Back up the key together with the database: without it, the stored instance credentials are unreadable
- Oxydeck runs as user 65532, which must be able to read the key file. Keep that file in a folder only you can open
- A host folder mounted on `/data` must belong to that user: `chown 65532:65532 folder`
- `OXYDECK_PUBLIC_URL` is the exact address seen by the browser
- Every variable of [Configuration](configuration.md) applies. `OXYDECK_LISTEN` (`0.0.0.0:8080`) and
  `OXYDECK_DATA_DIR` (`/data`) are already set

## Kubernetes with Helm

The settings are described in [`values.yaml`](../charts/oxydeck/values.yaml).

```sh
kubectl create namespace oxydeck
kubectl -n oxydeck create secret generic oxydeck --from-file=secret-key=./oxydeck-key
helm install oxydeck oci://ghcr.io/l0rd-be/charts/oxydeck --version 0.1.0 -n oxydeck -f my-values.yaml
```

`my-values.yaml`:

```yaml
oxydeck:
  publicUrl: https://oxydeck.example.org
secret:
  existingSecret: oxydeck
ingress:
  enabled: true
  className: nginx
  hosts:
    - host: oxydeck.example.org
      paths:
        - path: /
          pathType: Prefix
  tls:
    - secretName: oxydeck-tls
      hosts: [oxydeck.example.org]
```

From a clone of the repository, replace the chart address with `charts/oxydeck` and drop `--version`.

| Topic | What the chart does |
|---|---|
| Database | SQLite: one replica, `Recreate` strategy, a 1 Gi `ReadWriteOnce` volume claim kept on uninstall |
| Secrets | an existing Secret (`secret.existingSecret`, recommended) or one created from `secret.*`; mounted as files, never in the Pod spec |
| Pod Security | meets "restricted": non-root, read-only root filesystem, no capabilities, `RuntimeDefault` seccomp, no service account token |
| Writable paths | `/data` (the volume) and `/tmp` (16 Mi in memory) |
| Probes | startup, liveness and readiness on `/healthz`, which answers 200 if the database does |
| Resources | requests 10m CPU and 32 Mi, limits 500m and 128 Mi |
| Network | optional NetworkPolicy (`networkPolicy.enabled`): port 8080 from `ingressFrom`; DNS plus `egress` outwards. Open by default, to be tightened |
| Sidecars | `extraContainers`; under "restricted", give them the same `securityContext` |

### Keys of the Secret

| Key | Needed |
|---|---|
| `secret-key` | always |
| `oidc-client-secret` | with `oxydeck.oidc.issuer` |
| `admin-password-hash` | with `oxydeck.adminUser` |

Only the needed keys are mounted. If one is missing, `helm install` and `helm upgrade` refuse. Tools that render the
chart without the cluster, such as Argo CD, cannot check it: the Pod then stays in `ContainerCreating`, and
`kubectl describe pod` names the missing key.

### Good to know

- `oxydeck.publicUrl` must be the exact address of the Ingress: the `Origin` check and the OpenID Connect return
  address depend on it
- Without `oxydeck.adminUser`, the first visitor creates the admin account: do it before opening the Ingress
- OpenID Connect settings saved in the app win over `oxydeck.oidc.*`. To keep Git as the reference, save none there
- Back up the volume and the key together

## From source

Requires Rust 1.100 or later. No JavaScript tooling is needed.

```sh
git clone https://github.com/l0rd-be/Oxydeck.git oxydeck && cd oxydeck
cargo build --release
./target/release/oxydeck gen-key          # prints a key: keep it
OXYDECK_SECRET_KEY=<key> ./target/release/oxydeck
```

Then open `http://localhost:8080`.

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

The displayed version is the Git tag given by `OXYDECK_VERSION`. Without a tag it is the one of `Cargo.toml` followed by
"-dev": `.git` does not enter the build.

For another architecture, add `--platform linux/arm64`: the build stage cross-compiles, without emulation.

| Target | Content |
|---|---|
| default | the Oxydeck image |
| `binary` | the bare binary: `--target binary --output type=local,dest=dist` |
| `mock` | fake SABnzbd and qBittorrent, for the demo below |

| Choice | Why |
|---|---|
| Static musl binary | no shared library: SQLite and the TLS code are built in |
| `distroless/static`, `nonroot` | no shell, no package manager; brings the CA certificates, needed for HTTPS |
| Base images pinned by digest | the same base every time; Dependabot proposes the updates |
| `HEALTHCHECK` with `oxydeck healthcheck` | the image has no curl; Kubernetes uses the chart's probes instead |
| `.dockerignore` as an allow-list | no database, secret or `.git` can enter the build |

The image weighs about 16 MB on amd64 and 14 MB on arm64.

### Demo with fake servers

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

Open http://localhost:18080, create the account, then add the two instances:

| Type | Address | User | API key or password |
|---|---|---|---|
| SABnzbd | `http://127.0.0.1:8085` | | `demo-sab` |
| qBittorrent | `http://127.0.0.1:8086` | `demo` | `demo-qbit` |

To remove everything: `podman pod rm -f oxydeck-demo && podman volume rm oxydeck-demo`.

### Security checks

```sh
trivy image ghcr.io/l0rd-be/oxydeck:0.1.0
trivy fs --scanners vuln Cargo.lock
cargo audit
helm lint --strict charts/oxydeck --set secret.secretKey=x
trivy config --helm-set secret.secretKey=x charts/oxydeck
```

Scan both the image and `Cargo.lock`: the binary does not list its crates, so the image scan only sees the base image.
Trivy reports KSV-0125 on the chart because ghcr.io is not in its default list of trusted registries.

## CI and releases

| File | Role |
|---|---|
| `.github/workflows/ci.yml` | on every push to `main` and pull request: formatting, clippy, tests, `cargo check` for macOS and Windows, `cargo audit`, chart, workflows, image build without publishing |
| `.github/workflows/release.yml` | on a `vX.Y.Z` tag: image, binaries, chart and GitHub release |
| `.github/workflows/pr-title.yml` | on every pull request: the title follows the commit message rules of `CONTRIBUTING.md` |
| `.github/dependabot.yml` | weekly updates of actions, crates and base images |
| `cliff.toml` | sorting of the commits in the release notes, by git-cliff |

To release, set `version` in `Cargo.toml`, commit, then:

```sh
git tag v0.1.0
git push origin v0.1.0
```

The workflow refuses a tag that differs from `Cargo.toml`. A tag such as `v0.1.0-rc.1` makes a pre-release. It publishes:

- the image, tagged `0.1.0`, `0.1` and `latest` (a pre-release only gets its full version), with SBOM and provenance
- `oxydeck-v0.1.0-<target>.tar.gz`, or `.zip` for Windows, with `SHA256SUMS`: Linux (static), macOS and Windows, each
  for x86_64 and aarch64
- the chart, on GHCR and as a `.tgz` on the release
- the release notes; GitHub adds the source code archives itself

New packages on GHCR are private: after the first release, make the image and the chart public in their package settings.

While the repository is private, the cosign signature and the artifact attestations are skipped: the first would write
the repository's name to a public log, and the second need a public repository.
