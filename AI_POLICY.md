# AI policy

Oxydeck itself is written with the help of AI coding assistants, directed, reviewed and tested by its maintainer.
You may use them too.
These rules exist to keep unreviewed machine output out of the project, not to keep tools out, and they apply to the
maintainer as well.

## Rules

- You are the author of what you send, and you answer for it, whatever wrote the first draft
- Read every line before you send it, and be able to explain it without the tool.
  If you would not read it carefully yourself, do not ask a reviewer to
- Build it, run the tests and try it in the demo yourself.
  Say in the pull request what you did not test
- Say in the pull request description when a significant part of the change came from a tool, and which part
- Write issues, pull request descriptions and review answers in your own words.
  A tool may help you translate or proofread them, not write them for you
- No autonomous agent opens issues or pull requests here, or answers a review
- Check a bug or a vulnerability found by a tool before you report it: reproduce it on a real build, and give the steps.
  The same goes for [security reports](SECURITY.md)
- Send only what you have the right to license under the GPL-3.0-or-later.
  Do not use a tool to rewrite code whose licence does not allow it
- Keep changes small enough to be reviewed by a person

## What needs no mention

Spelling, completion, formatting and translation help.
The threshold is a significant part of the change that you did not write yourself.

## If the rules are not followed

The issue or pull request is closed without a detailed review.
Repeated cases are handled as any other disruptive behaviour: the account may be blocked from the repository.

## Licence

The rules above change nothing in the [licence of contributions](CONTRIBUTING.md#license): whatever tool helped, you
state that you have the right to send the change under the GPL-3.0-or-later.
