# Development

```sh
dev/run.sh demo        # fake SABnzbd and qBittorrent, then Oxydeck from source
dev/run.sh compose     # real SABnzbd and qBittorrent in containers, and Oxydeck from the Dockerfile
cargo fmt && cargo clippy --all-targets && cargo test
```

In debug builds, the files in `assets/` are read again at each request. Both stacks are described in
[dev/README.md](../dev/README.md), and the way to send a change in [CONTRIBUTING.md](../CONTRIBUTING.md).

## Demo with fake servers

A fake SABnzbd and a fake qBittorrent, to try Oxydeck without touching real ones. One command starts both:

```sh
cargo run --example mock
```

Then start Oxydeck with a separate database, `OXYDECK_DATA_DIR=./data/demo`, and add:

| Software | Address | Username | API key or password |
|---|---|---|---|
| SABnzbd | `http://127.0.0.1:8085` | | `demo-sab` |
| qBittorrent | `http://127.0.0.1:8086` | `demo` | `demo-qbit` |

- Everything is made up and kept in memory: starting the command again starts from scratch
- Queues move every second and never run dry. A finished download goes to the history, sometimes as a failure
- Pause, limits, priority, adding, deleting and retrying act on these fake servers
- A link or file containing `refused` is refused, and one failure in two can't be retried
- A download whose name contains `stuck` resists deletion
- The fake qBittorrent starts with limits in force, 40 MB/s down and 5 MB/s up, to show their badges
- Deleting a torrent with its data frees its space. It keeps 12 to 20 GB free: a disk size of 140 GB puts it under the
  warning threshold
- They only listen on 127.0.0.1 and are not part of the production binary

## Layout

| Folder | Contents |
|---|---|
| `src/clients/` | SABnzbd and qBittorrent, brought to the same types |
| `src/hub.rs` | regular readings, chart points and the ends of downloads |
| `src/authz.rs`, `src/web/access.rs` | who may do what |
| `src/web/` | pages and actions |
| `src/options.rs`, `src/units.rs` | shared settings and units |
| `src/i18n/` | texts: the English in the code is the key, one file per other language |
| `templates/`, `assets/` | HTML, styles and scripts |
| `examples/mock.rs` | fake servers |

Tests fail if a route has no access rule, if a text is missing in a language or loses a value there, or if a label breaks
the writing rules.

## Texts and languages

Code, comments and logs are in English. A displayed text is written in English inside `t!` or `msg!`; the same English
phrase with two meanings takes a context, `"[[item]] Pause"`, never shown. A text with a number is written
`tn!(n, "{0} file|{0} files", n)`: two forms, three in Czech, Polish and Ukrainian, following the CLDR rules. Scripts hold
no text: they read the `data-text-*` attributes of `base.html`.

To add a language: a file in `src/i18n/`, its line in `Lang` and in `TABLES`, and if needed its plural rule and date
format. The tests then list the texts it lacks.

## Releasing

The version shown is the Git tag, given at build time by `OXYDECK_VERSION`, with or without "v". Without it, it is a
development version: "0.1.0-dev (5823d61)", or "0.1.0-dev" when Git or `.git` is missing.

1. Bump `version` in `Cargo.toml`, run `cargo test`, then commit
2. Tag the same number: `git tag v0.1.0`
3. Build with that tag: `OXYDECK_VERSION=v0.1.0 cargo build --release`

The repository URL lives in one place in the code, `repository` in `Cargo.toml`: the GitHub link of the menu and the
check for new Oxydeck versions both come from it. Empty, Oxydeck shows no GitHub logo and does not look for its own new
versions.


What could come next is in [docs/ideas.md](ideas.md); nothing there is started or promised.
