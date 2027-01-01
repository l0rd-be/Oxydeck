# Security

- API keys and instance passwords are encrypted in the database, and never sent back to the browser
- A saved key or password only goes to the address and software it was saved for: changing either asks for it again
- The API key of SABnzbd travels in the body of the requests, never in their address, which ends up in access logs
- An added link often holds a personal key. Oxydeck hands it over without opening it, and writes it neither to the
  database, nor to the logs, nor to an error message
- The links of a search hold the API key of Prowlarr or Jackett, which opens all of it. They stay on the server: the page
  gets a number, and Oxydeck fetches the file itself to hand it over. It calls only the address saved for each; when one
  answers with the address of an indexer, that one is handed over without being opened, like an added link
- Jackett only takes its API key in the address, where a proxy between it and Oxydeck may log it
- Every change must come from Oxydeck's own address (`Origin` header)
- A session lasts 12 hours, or 30 days with "Remember me", which is ticked by default. An OpenID Connect session always
  lasts 12 hours, and ends at once when OpenID Connect is turned off or moves to another issuer
- The last search is kept in the tab that made it, for the page to show it again: its text, its filters and the number of
  its results, without any link. Closing the tab or signing out removes it
- Signing out removes the cookie from the browser. Sessions are not kept on the server, so a copy of the cookie taken
  before stays valid until it expires. Changing `OXYDECK_SECRET_KEY` ends every session; what else a new key costs is
  in [Configuration](configuration.md#data-and-backup)
- Passwords have 10 to 1024 characters and are stored as Argon2 hashes. A wrong one is answered after a second, and only
  three are checked at once: this slows guessing down, but locks nobody out. For more, limit `/login` on the proxy
- Until the first account exists, whoever opens Oxydeck first becomes its global admin. Create it before making the
  address public, or set it through the environment
- Pages run only Oxydeck's own scripts, and can't be shown inside another site (`Content-Security-Policy`). Inline styles
  are allowed, for the main colour
- The signature of the OpenID Connect ID token is not checked: Oxydeck gets the token straight from the provider, never
  through the browser, and the specification then accepts the TLS connection in its place. That is why the issuer must
  be an `https://` address, except on the same machine. Issuer, audience, expiry and nonce are checked
- Pages and figures are never cached (`Cache-Control: no-store`): after signing out, "Back" shows none of them
- Errors of the database or the system go to the log, never to the page

Serve Oxydeck over `https://`, behind a reverse proxy that handles TLS; browser notifications need it too, away from
`localhost`. The proxy must pass the `Origin` header on unchanged, and `OXYDECK_PUBLIC_URL` must be the address typed in
the browser, otherwise every change is refused. `Strict-Transport-Security` is left to the proxy.

Never expose an Oxydeck started with `OXYDECK_AUTH=none`.

## Checking a release

The image and the Helm chart are signed by the release workflow with [cosign](https://docs.sigstore.dev/cosign/),
without a key to keep. Signing starts with the first release made from the public repository.

```sh
cosign verify ghcr.io/l0rd-be/oxydeck:0.3.4 \
  --certificate-identity-regexp '^https://github.com/l0rd-be/Oxydeck/\.github/workflows/release\.yml@refs/tags/' \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com
```

The chart is checked the same way, at `ghcr.io/l0rd-be/charts/oxydeck:0.3.4`.

Each release also carries `oxydeck-<version>.cdx.json`, the list of every crate built into the binaries, in the
[CycloneDX](https://cyclonedx.org/) format. To read it without installing anything, open it in
[Sunshine](https://cyclonedx.github.io/Sunshine/): the file stays in the browser.

To report a vulnerability, see [SECURITY.md](../SECURITY.md).
