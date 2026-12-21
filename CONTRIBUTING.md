# Contributing to Oxydeck

Thanks for helping. Issues and pull requests are welcome on
[github.com/l0rd-be/Oxydeck](https://github.com/l0rd-be/Oxydeck).

## Prerequisites

- Rust 1.100 or later, stable, with `rustfmt` and `clippy`: the version the `Dockerfile` builds with
- Nothing else for the code: no JavaScript tooling, no database server. SQLite is built in
- Docker Compose or podman-compose, only for the stack with real SABnzbd and qBittorrent

## Build and run

```sh
cargo build
dev/run.sh demo
```

`dev/run.sh demo` starts fake SABnzbd and qBittorrent servers, then Oxydeck on http://127.0.0.1:8080 with a database of
its own in `data/dev`. `dev/run.sh compose` starts real SABnzbd and qBittorrent in containers instead. Both are described
in [dev/README.md](dev/README.md).

Try changes against these, never against real instances you care about. In debug builds, `assets/` is read again at
each request: a reload is enough after a CSS or script change.

## Tests and checks

```sh
cargo fmt
cargo clippy --all-targets
cargo test
```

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
- To add a language: a file in `src/i18n/`, its line in `Lang` and in `TABLES`, and if needed its plural rule and date
  format
- To improve a translation, edit that language's file only. Reviews by native speakers are especially welcome: the
  languages other than English and French have not had one

Writing rules for displayed texts:

- Short, plain and neutral: say what happens, no marketing
- Titles and buttons use an infinitive or a noun, in sentence case: "Add a download", "Clear queue"
- No help sentence under a title or a field, no "·" separator, no final period on a label or a single sentence
- "—" for an empty value

## Fork, branch and pull request

For a large change, open an issue first to agree on it.

1. Fork the repository with the "Fork" button on GitHub, then clone your fork and link it to the original:

   ```sh
   git clone https://github.com/<you>/Oxydeck.git
   cd Oxydeck
   git remote add upstream https://github.com/l0rd-be/Oxydeck.git
   ```

2. Create a branch from an up-to-date `main`, named after the change: `feat/browser-notifications`, `fix/qbit-login`,
   `docs/helm-example`. One subject per branch, and no work on `main` itself:

   ```sh
   git fetch upstream
   git switch -c fix/qbit-login upstream/main
   ```

3. Commit, following the [rules below](#commit-messages), then push the branch to your fork:

   ```sh
   git push -u origin fix/qbit-login
   ```

4. Open the pull request towards `main` of `l0rd-be/Oxydeck`, from the link that `git push` prints or from GitHub, and
   fill in the template. A draft is fine for early feedback. Leave "Allow edits by maintainers" ticked
5. If `main` moves in the meantime, rebase rather than merge:

   ```sh
   git fetch upstream
   git rebase upstream/main
   git push --force-with-lease
   ```

6. Answer the review with new commits on the same branch. The pull request is squashed into one commit when merged, and
   its title becomes the commit message

Never commit a secret, a database or a real address. If one slips in, change the secret first: removing the commit is not
enough.

## Commit messages

Commits and pull request titles follow [Conventional Commits](https://www.conventionalcommits.org/en/v1.0.0/). The
release notes are sorted from them, and the CI checks the title of each pull request.

```text
<type>(<scope>): <description>

<body: why, and what a reviewer should know>

<footer: Closes #12, BREAKING CHANGE: ...>
```

| Type | For |
|---|---|
| `feat` | something new for the user |
| `fix` | a bug fix |
| `perf` | the same result, faster or lighter |
| `refactor` | code that changes without changing what it does |
| `style` | formatting only |
| `docs` | documentation |
| `test` | tests only |
| `build` | dependencies, `Dockerfile`, Helm chart |
| `ci` | GitHub workflows |
| `chore` | anything else |
| `revert` | the undoing of an earlier commit |

- The scope is optional, in lower case: `qbit`, `sab`, `oidc`, `ui`, `i18n`, `chart`…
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

## Before asking for a review

- [ ] `cargo fmt`, `cargo clippy --all-targets` and `cargo test` pass
- [ ] The title follows the commit message rules above
- [ ] Tried in the demo, or in the compose stack for a change to a client
- [ ] New texts translated in every file of `src/i18n/`, or listed in the pull request for others to translate
- [ ] No link, file content, API key or password in logs, errors or addresses
- [ ] `docs/` updated if the change is visible to users or adds a setting
- [ ] Screenshots for a visible change, light and dark

## License

By contributing, you agree that your contributions are licensed under the GPL-3.0-or-later, like the rest of Oxydeck.
