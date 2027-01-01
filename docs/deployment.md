# Deploying Oxydeck

The container image on its own, the [Helm chart](#kubernetes-with-helm) on Kubernetes, or a build
[from source](#from-source). The image and the chart are published with each release, from 0.1.0 on:

- image: `ghcr.io/l0rd-be/oxydeck`, for linux/amd64 and linux/arm64
- chart: `oci://ghcr.io/l0rd-be/charts/oxydeck`

A release tagged `v0.1.0` gives the image and the chart the version `0.1.0`, without the "v". To run a commit that has
no release, [build the image](development.md#building-the-image).

![Oxydeck between the browser and the SABnzbd and qBittorrent instances, Prowlarr and Jackett, with its database and its secret key](architecture.drawio.png)

The drawing opens in [draw.io](https://www.drawio.com/) as it is: the diagram is stored in the image.

## Container

```sh
docker run --rm ghcr.io/l0rd-be/oxydeck:0.3.5 gen-key > oxydeck-key
chmod 644 oxydeck-key
docker run -d --name oxydeck -p 8080:8080 \
  --read-only --cap-drop ALL --security-opt no-new-privileges \
  -v oxydeck-data:/data \
  -v ./oxydeck-key:/run/secrets/oxydeck-key:ro \
  -e OXYDECK_SECRET_KEY_FILE=/run/secrets/oxydeck-key \
  -e OXYDECK_PUBLIC_URL=https://oxydeck.example.org \
  ghcr.io/l0rd-be/oxydeck:0.3.5
```

- Oxydeck runs as user 65532, not as you: the key file must be readable by others, hence `chmod 644`. Keep it in a
  folder only you can open (`chmod 700`), and [back it up with the database](configuration.md#data-and-backup)
- A host folder mounted on `/data` must belong to that user: `chown 65532:65532 folder`
- `OXYDECK_PUBLIC_URL` is the exact address seen by the browser: see [Security](security.md)
- Every variable of [Configuration](configuration.md) applies. `OXYDECK_LISTEN` (`0.0.0.0:8080`) and
  `OXYDECK_DATA_DIR` (`/data`) are already set

## Kubernetes with Helm

See the [README of the chart](../charts/oxydeck/README.md).

## From source

Requires Rust, at least the `rust-version` of [`Cargo.toml`](../Cargo.toml). No JavaScript tooling is needed.

```sh
git clone https://github.com/l0rd-be/Oxydeck.git oxydeck && cd oxydeck
cargo build --release
./target/release/oxydeck gen-key          # prints a key: keep it
OXYDECK_SECRET_KEY=<key> ./target/release/oxydeck
```

Then open `http://localhost:8080`.
