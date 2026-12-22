# Oxydeck Helm chart

Installs [Oxydeck](https://github.com/l0rd-be/Oxydeck), a dashboard for SABnzbd and qBittorrent. The chart is published
with each release, from 0.1.0 on, at `oci://ghcr.io/l0rd-be/charts/oxydeck`.

Every setting is described in [`values.yaml`](values.yaml).

## Install

```sh
docker run --rm ghcr.io/l0rd-be/oxydeck:0.2.2 gen-key > oxydeck-key
kubectl create namespace oxydeck
kubectl -n oxydeck create secret generic oxydeck --from-file=secret-key=./oxydeck-key
helm install oxydeck oci://ghcr.io/l0rd-be/charts/oxydeck --version 0.2.2 -n oxydeck -f my-values.yaml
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

## Keys of the Secret

| Key | Needed |
|---|---|
| `secret-key` | always |
| `oidc-client-secret` | with `oxydeck.oidc.issuer` |
| `admin-password-hash` | with `oxydeck.adminUser` |

Only the needed keys are mounted. When the Secret exists and lacks one of them, `helm install` and `helm upgrade`
refuse. Nothing is checked if the Secret does not exist yet, or with tools that render the chart without the cluster,
such as Argo CD: the Pod then stays in `ContainerCreating`, and `kubectl describe pod` names what is missing.

Without `secret.existingSecret`, the chart creates the Secret from `secret.*`. The admin password hash contains commas,
which `--set` splits: give it in a values file, with `--set-file`, or in an existing Secret, never with `--set`.

## Before exposing it

- `oxydeck.publicUrl` must be the exact address of the Ingress, and the first visitor creates the admin account unless
  `oxydeck.adminUser` is set: see [Security](https://github.com/l0rd-be/Oxydeck/blob/main/docs/security.md)
- OpenID Connect settings saved in the app win over `oxydeck.oidc.*`: see
  [Accounts and sign-in](https://github.com/l0rd-be/Oxydeck/blob/main/docs/accounts.md#openid-connect-sign-in). To
  keep Git as the reference, save none there
- Back up the volume and the key together: see
  [Data and backup](https://github.com/l0rd-be/Oxydeck/blob/main/docs/configuration.md#data-and-backup)
