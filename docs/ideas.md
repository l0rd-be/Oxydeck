# Ideas for later

None of this has been started. Each idea keeps the precautions it calls for.

## Details of a download

Show where a download comes from:

- qBittorrent: the tracker (`tracker`, `trackers_count`, then `/api/v2/torrents/trackers`).
- SABnzbd: in the history, the "Servers" and "Source" lines of `stage_log`, and `url_info`. The queue does not give them.

Sonarr and Radarr often send the NZB as a file: the original site is then unknown.

Precaution: show only the host name. A tracker or indexer address often holds a personal key, which must appear neither on
screen nor in the logs.

## Webhook notifications

One generic webhook, which covers ntfy, Discord, Gotify and Home Assistant:

- address, method, and optional headers kept encrypted;
- a body template with `{title}`, `{message}`, `{instance}`, `{priority}`;
- events to tick: download completed, download failed, instance offline then back, disk under the threshold;
- a "Send a test" button.

Precautions: for global admins only. Addresses and tokens never in the logs. No burst of messages, and a limited number of
retries.

## Backup and restore of the settings

Export then import instances, accounts and settings. Secrets stay encrypted in the export, or are left out on request.
What will be replaced must be shown before a restore.

## Slow mode and global pause

One button that puts every instance at a chosen limit, or pauses them, then puts them back as they were. The starting state
of each instance has to be remembered to restore it.

## Statistics over time

Volumes received and sent per day, week and month, for each instance. Old data is purged to limit the size of the database.

## Action log

Who did what and when: pause, limit, add, delete, setting. Never write a link in it, nor the name of a `.torrent` file with
its key, nor a secret.

## Prometheus metrics

A `/metrics` address with speeds, queues and free space. It must be protected, by a token or a private network, and give no
download name.

## Code quality and supply chain

- SonarQube Cloud (or a self-hosted SonarQube) on pull requests: code quality, duplication and test coverage.
- A full dependency scan (SCA) in the CI: Trivy or Grype on the image and `Cargo.lock`, with a severity that blocks the merge.
  Today the CI only runs `cargo audit` and Dependabot.
- An SBOM for the binaries and as a file of each release. Today only the image has one.

Precaution: the Sonar token is a CI secret, never available to pull requests from forks.

## Signed container image

The release workflow already signs the image with cosign, without a key to keep, but skips it while the repository is
private: the signature would publish its name in the public Rekor log. To do once the repository is public:

- check the signature of the first public release with `cosign verify`, and give the command in `docs/security.md`;
- sign the Helm chart as well.
