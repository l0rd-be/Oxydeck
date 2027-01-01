# Contributing to Oxydeck

Thanks for helping. Issues and pull requests are welcome on
[github.com/l0rd-be/Oxydeck](https://github.com/l0rd-be/Oxydeck).

## Prerequisites

To build, test and run the [demo](dev/README.md#demo):

- Stable Rust with `rustfmt` and `clippy`, at least the `rust-version` of `Cargo.toml`, installed with
  [rustup](https://rustup.rs): the Rust of a distribution is often too old.
  CI uses the version of the `Dockerfile`'s builder image
- A C toolchain: SQLite and the TLS library are compiled with the project
- `git`, `bash` and `curl`: the demo script uses them
- Ports 8080 and 8085 to 8088 free on 127.0.0.1, for the demo
- Network access on the first build, for the crates.
  Behind a proxy, set `HTTPS_PROXY` first

```sh
# macOS
xcode-select --install

# Fedora, AlmaLinux, RHEL
sudo dnf install -y gcc gcc-c++ make cmake perl git curl

# Debian, Ubuntu
sudo apt install -y build-essential cmake perl git curl
```

`cmake` and `perl` are there for the TLS library.
A plain C compiler is often enough for it, but not on every system.

Nothing else for the code: no JavaScript tooling, no database server, no OpenSSL headers.

For the [stack with real SABnzbd and qBittorrent](dev/README.md#compose), only Docker Compose or podman-compose:
Oxydeck is built in a container there, so Rust is not needed.

## Build and run

```sh
cargo build
dev/run.sh demo
```

`dev/run.sh demo` starts Oxydeck against fake SABnzbd and qBittorrent servers; `dev/run.sh compose` uses real ones in
containers. Both are described in [dev/README.md](dev/README.md). Try changes against these, never against real
instances you care about.

## Tests and checks

```sh
cargo fmt
cargo clippy --all-targets
cargo test
```

A change to the pages is also tried in two browsers, a computer and a phone: see
[the browser tests](tests/browser/README.md).

Run all three before sending a change; clippy should print no warning. Some tests guard rules that are easy to miss:

- Every route needs an access rule in `src/web/tests/roles.rs`
- Every displayed text must exist in every language file, with the same values (`{0}`, `{1}`)
- Labels follow the writing rules below

A change that fixes a bug comes with a test that fails without it. A change to a page is also worth a look in the demo,
in light and dark themes, on a narrow window, and with the keyboard.

## Code style

- `cargo fmt`, with the settings of `rustfmt.toml`
- English everywhere in the code: names, comments, logs, commit messages
- Comments say why, not what. Keep them short
- Never log, store or show a download link, the contents of a `.torrent` or `.nzb` file, an API key or a password:
  links and files often hold a personal tracker or indexer key
- Oxydeck hands links over to the download client and never fetches them itself
- Icons come from [Tabler Icons](https://tabler.io/icons), added to `assets/icons.svg`

## Texts and translations

The English text in the code is the source: write it inside `t!` or `msg!`, and `tn!` when it holds a number. The
["Texts and languages"](docs/development.md#texts-and-languages) section explains contexts and plural forms.

- To change or add a text, add its translation to each file in `src/i18n/`. `cargo test` lists what is missing
- To add a language: a file in `src/i18n/`, its line in `Lang` and in `TABLES`, and if needed its plural rule
- To improve a translation, edit that language's file only. Reviews by native speakers are especially welcome: the
  languages other than English and French have not had one

Writing rules for displayed texts:

- Short, plain and neutral: say what happens, no marketing
- Titles and buttons use an infinitive or a noun, in sentence case: "Add a download", "Clear queue"
- No help sentence under a title or a field, no "·" separator, no final period on a label or a single sentence
- "—" for an empty value

## Pull requests

Oxydeck follows the usual GitHub flow of
[fork, branch and pull request](https://docs.github.com/en/get-started/exploring-projects-on-github/contributing-to-a-project),
with these rules of its own:

- For a large change, open an issue first to agree on it
- One subject per branch, named after the change: `feat/browser-notifications`, `fix/qbit-login`, `docs/helm-example`
- If `main` moves in the meantime, rebase rather than merge
- Answer the review with new commits on the same branch. The pull request is squashed into one commit when merged, and
  its title becomes the commit message
- Fill in the pull request template: it holds the checks to go through before asking for a review
- Never commit a secret, a database or a real address. If one slips in, change the secret first: removing the commit is
  not enough

## Commit messages

Commits and pull request titles follow [Conventional Commits](https://www.conventionalcommits.org/en/v1.0.0/). The
release notes are sorted from them, and the CI checks the title of each pull request.

- Accepted types: `feat`, `fix`, `perf`, `refactor`, `style`, `docs`, `test`, `build`, `ci`, `chore`, `revert`
- The type says what changes for whoever runs Oxydeck, wherever the change is made: a new chart setting is a `feat`.
  `build` is for dependencies and packaging that change nothing for them, `ci` for GitHub workflows
- The scope is optional, in lower case, and says where: `qbit`, `sab`, `oidc`, `ui`, `i18n`, `chart`…
- The description is in English, in the imperative, with no capital letter and no final period
- The first line has 72 characters at most. The body comes after a blank line, wrapped at 72 characters
- A change that breaks an existing installation takes a `!`, and a `BREAKING CHANGE:` footer that says what to do
- One change per commit

```text
feat(ui): notify the browser when a download ends
fix(qbit): accept the session cookie of qBittorrent 5.2
docs: add an Ingress example
feat(chart)!: require an existing Secret
```

## Use of AI tools

AI tools are allowed, unreviewed machine output is not: read the [AI policy](AI_POLICY.md) before sending a change
written with one.
A contribution that does not follow it is closed without a detailed review.

## License

By contributing, you agree that your contributions are licensed under the GPL-3.0-or-later, like the rest of Oxydeck.
