# Configuration

## Environment variables

| Variable | Default | Purpose |
|---|---|---|
| `OXYDECK_SECRET_KEY` | required | 32 bytes in base64, to encrypt secrets and cookies: `oxydeck gen-key` |
| `OXYDECK_LISTEN` | `0.0.0.0:8080` | listening address |
| `OXYDECK_DATA_DIR` | `./data` | folder of the database |
| `OXYDECK_PUBLIC_URL` | `http://localhost:8080` | address seen by the browser; with `https://`, cookies are marked `Secure` |
| `OXYDECK_POLL_SECS` | `5` | reading period in seconds, until one is chosen in Settings |
| `OXYDECK_ADMIN_USER`, `OXYDECK_ADMIN_PASSWORD_HASH` | | global admin set by the environment: `oxydeck hash-password <password>` |
| `OXYDECK_OIDC_ISSUER` | | provider address; the next three become required |
| `OXYDECK_OIDC_CLIENT_ID`, `OXYDECK_OIDC_CLIENT_SECRET` | | client at that provider |
| `OXYDECK_OIDC_ALLOWED_GROUP` | | group allowed to sign in |
| `OXYDECK_OIDC_ADMIN_GROUP` | | group of global admins, optional |
| `OXYDECK_OIDC_NAME` | `OpenID Connect` | name on the sign-in button |
| `OXYDECK_OIDC_SCOPES` | `openid profile groups` | requested scopes |
| `OXYDECK_OIDC_GROUPS_CLAIM` | `groups` | token claim that holds the groups |
| `OXYDECK_AUTH` | | `none`: no sign-in, everyone is a global admin. Local development only |
| `OXYDECK_DEMO_RELEASE` | | made-up version, to see the update note |
| `RUST_LOG` | `info` | log detail |

Any `OXYDECK_…` variable can be read from a file, handy for a mounted secret:
`OXYDECK_SECRET_KEY_FILE=/run/secrets/oxydeck-key`.

Oxydeck refuses to start, and says why, rather than run with less protection than intended:

- a `…_FILE` that is missing, unreadable or empty
- only one of `OXYDECK_ADMIN_USER` and `OXYDECK_ADMIN_PASSWORD_HASH`, or a value that is not a hash
- an `OXYDECK_PUBLIC_URL` that is not an `http` or `https` address
- a database written by a newer version of Oxydeck, or by a development build older than 0.1.0

## Data and backup

Everything is in `oxydeck.db`: instances, accounts, preferences, settings, and the last two hours of the charts. These
are written once a minute and when Oxydeck stops, so a restart only leaves a gap in the curves: the time it was stopped,
and up to a minute more if it was killed. The history is asked from the software at each display.

- Back up the database together with `OXYDECK_SECRET_KEY`. With another key, Oxydeck still starts, but:
  - every session ends
  - each instance whose saved API key or password can't be decrypted shows as offline, with the error "can't decrypt
    the secret (did OXYDECK_SECRET_KEY change?)", until its API key or password is entered again in its form
  - the saved OpenID Connect settings and the preferences of each account can't be read either, and must be entered
    again
- A new version may upgrade the database on first start, with no way back: copy `oxydeck.db` first, Oxydeck stopped

## Health and shutdown

- `GET /healthz` answers 200 `ok` when the database answers, 503 otherwise, with no sign-in and no setup redirect: for
  Kubernetes probes
- `oxydeck healthcheck` asks it on the port of `OXYDECK_LISTEN` and exits with 0 on a 200, 1 otherwise, within
  5 seconds: for the `HEALTHCHECK` of an image with no shell or curl. It reads the variable itself, not
  `OXYDECK_LISTEN_FILE`
- Oxydeck stops cleanly on Ctrl-C and on SIGTERM, the signal Docker and Kubernetes send
