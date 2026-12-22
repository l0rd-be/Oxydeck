#!/usr/bin/env bash
# Builds the documentation of the site (site/docs/) from docs/, with mdBook.
# Links that leave docs/ are pointed at the repository on GitHub: the book holds docs/ only.
set -euo pipefail
cd "$(dirname "$0")/.."
src=target/book-src
rm -rf "$src" site/docs
mkdir -p "$src"
cp -R docs/. "$src/"
cp site/book/SUMMARY.md site/book/index.md "$src/"
for page in "$src"/*.md; do
  sed -i.bak -E 's#\]\(\.\./([^)]+)\)#](https://github.com/l0rd-be/Oxydeck/blob/main/\1)#g' "$page"
  rm "$page.bak"
done
mdbook build site/book
