# Third-party components

These files are bundled in the binary, each under its own license:

| Component | Files | License |
|---|---|---|
| [htmx](https://github.com/bigskysoftware/htmx) 2.0.11 | `assets/vendor/htmx.min.js` | 0BSD |
| [uPlot](https://github.com/leeoniya/uPlot) 1.6.32 | `assets/vendor/uPlot.iife.min.js`, `assets/vendor/uPlot.min.css` | MIT, [assets/LICENSE-uplot.txt](../assets/LICENSE-uplot.txt) |
| [Tabler Icons](https://github.com/tabler/tabler-icons) | `assets/icons.svg` | MIT, [assets/LICENSE-tabler-icons.txt](../assets/LICENSE-tabler-icons.txt) |
| [Lucide](https://github.com/lucide-icons/lucide) 1.98.0 | `assets/icons.svg`: `turtle` and `rabbit` | ISC, [assets/LICENSE-lucide-icons.txt](../assets/LICENSE-lucide-icons.txt) |
| [Inter](https://github.com/rsms/inter) | `assets/fonts/inter-1.woff2` | SIL OFL 1.1, [assets/LICENSE-inter.txt](../assets/LICENSE-inter.txt) |
| [Bricolage Grotesque](https://github.com/ateliertriay/bricolage) | `assets/fonts/bricolage-grotesque-2.woff2` | SIL OFL 1.1, [assets/LICENSE-bricolage-grotesque.txt](../assets/LICENSE-bricolage-grotesque.txt) |
| [SABnzbd](https://github.com/sabnzbd/sabnzbd) logo | `assets/logos/sabnzbd.svg` | GPL-2.0-or-later, [assets/LICENSE-sabnzbd-logo.txt](../assets/LICENSE-sabnzbd-logo.txt) |
| [qBittorrent](https://github.com/qbittorrent/qBittorrent) logo | `assets/logos/qbittorrent.svg` | GPL-3.0-or-later, [assets/LICENSE-qbittorrent-logo.txt](../assets/LICENSE-qbittorrent-logo.txt) |

Rust crates are listed in `Cargo.lock`, each with its own license.

The two logos name the software an instance runs.
They belong to their projects: Oxydeck is not affiliated with SABnzbd or qBittorrent.

## Showcase site

The site in `site/` carries a few more files, none of them in the binary.

| Component | Files | License |
|---|---|---|
| [Fira Code](https://github.com/tonsky/FiraCode) | `site/fonts/fira-code-1.woff2` | OFL-1.1, [site/fonts/LICENSE-fira-code.txt](../site/fonts/LICENSE-fira-code.txt) |
| Logos of Kubernetes, Docker, Keycloak, Rust, Prowlarr and Jackett, from [Dashboard Icons](https://github.com/homarr-labs/dashboard-icons) | `site/img/brands/` | Apache-2.0 for the collection, each logo a trademark of its owner: [site/img/brands/NOTICE.txt](../site/img/brands/NOTICE.txt) |
| SABnzbd and qBittorrent logos | `site/img/sabnzbd.svg`, `site/img/qbittorrent.svg` | copies of `assets/logos/`, same licenses, kept beside them in `site/img/` |
