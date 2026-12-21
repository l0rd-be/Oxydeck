# Using Oxydeck

## First run

1. Open Oxydeck in a browser
2. Create the admin account. The first visitor can do it, so do it before making the address public, or set
   `OXYDECK_ADMIN_USER` and `OXYDECK_ADMIN_PASSWORD_HASH`
3. Add a first instance, or skip this step

| Software | Address | Credentials |
|---|---|---|
| SABnzbd | the address of its web interface | the full API key, not the NZB key |
| qBittorrent 4 or 5 | the address of its web UI | the username and password of that UI |

"Test" checks the connection without saving anything.

Afterwards, "Add an instance" on the dashboard, or "+" on the Instances page, opens a dialog; each row of that page
edits or deletes its instance from its "Actions" menu. The dialog shows the test result and any error without closing.

## Dashboard

- Speed of all instances together, over 15 minutes or 2 hours
- One row per instance: download, upload, queue, time left, free space and version
- Overview: queued, instances connected, total downloaded, total uploaded and ratio
- The colour of the server icon gives the state: green online, amber paused, red offline
- A disk that is nearly full is flagged under the instance name

An empty or missing value shows as "—".

## Instance page

- **Pause and resume**, and for SABnzbd a pause of 30 minutes or 1 hour
- **Speed limits**: download, and upload for qBittorrent, from presets or typed in. A limit in force shows as a badge,
  here and on the dashboard row; its cross removes that limit at once, without confirmation. A Viewer sees the badge
  without the cross
- **Disk space**: a pie of used and free, each slice with its percentage (just outside when the slice is too thin), amber then red past the thresholds set in Settings. SABnzbd gives the disk size;
  qBittorrent does not, so type it under "Edit", otherwise only the free space shows, without alerts
- **Queue**: the first 50 downloads, with category and tags, and for each one pause, priority and delete. For SABnzbd,
  "Clear queue" deletes the whole queue

| | SABnzbd | qBittorrent |
|---|---|---|
| Priority | force, high, normal, low | top, up, down, bottom |
| Requirement | none | queueing enabled in qBittorrent |

SABnzbd resumes on its own a paused download whose priority changes.

## Adding a download

The "+" button on the dashboard, or on an instance page, opens a dialog.

| Type | Accepted link | Files |
|---|---|---|
| Torrent, to qBittorrent | `magnet:`, or an `http` or `https` URL of a `.torrent` file | `.torrent`, 10 MB at most |
| NZB, to SABnzbd | an `http` or `https` URL of an NZB file | `.nzb`, 50 MB at most |

- One link, or up to 20 files dropped or picked, with an optional category from those of the instance
- Files are sent one after the other; a refused file turns red without stopping the others
- Oxydeck never downloads the link itself: it hands it over. Neither links nor file contents are logged, since they
  often hold a personal tracker or indexer key
- A magnet pasted into "Add an NZB" switches the dialog to qBittorrent
- "Link sent" means the software accepted the link, not that the download succeeded
- If the link is refused, the dialog stays open with the link typed

## Deleting a download

The bin is in the queue, and in the history for qBittorrent. Nothing is deleted before confirmation, and focus starts on
"Cancel". Files stay on disk by default; "Delete the files already downloaded too" erases them for good, and is unticked
each time the dialog opens. SABnzbd's "Clear queue" follows the same rules and says what stayed queued, if anything did.

## History

- Finished downloads of all instances, newest first
- Filter by instance, search by name, and 10, 20 or 50 rows per page, kept per account
- A SABnzbd failure keeps its reason and a "Retry" button. On success the download goes back to the queue and leaves the
  history; SABnzbd refuses if it has nothing left to resume from, and the row then stays
- For qBittorrent, these are the completed torrents still present

## Appearance, language and units

These choices belong to each account:

- **Theme**: light or dark from the icon at the top of the page; "System" in "My preferences"
- **Main colour**: in the account menu, top right. Seven suggested colours, or a picker with a shade square, a hue bar
  and a `#rrggbb` code, usable with the arrow keys too
- **Language**: from the globe at the bottom of the menu. Czech, Dutch, English, Finnish, French, German, Italian,
  Norwegian Bokmål, Polish, Spanish, Swedish and Ukrainian. "Automatic" takes the first of them among the browser's
  languages, otherwise English
- **Display name**: in "My preferences", except for an OpenID Connect account, whose name comes from the provider
- **Password**: in "My preferences", for an account created in Oxydeck: the current one is asked, and the new one
  has 10 characters at least
- **Units**: in "My preferences"

| Choice | Base | Example |
|---|---|---|
| MB, default | 1024 | 1.80 TB |
| MiB | 1024 | 1.80 TiB |
| MB | 1000 | 1.98 TB |

## Browser notifications

A switch in "My preferences", off by default. The browser asks for permission when it is switched on, never when a page
loads. If permission is refused, or the browser can't show notifications, a line says so and the switch stays off. The
choice is kept by the browser, not by the account.

- One notification when a download completes ("Completed" for SABnzbd, 100 % for qBittorrent) or fails, with its name
  and instance. A click opens the instance
- Nothing for what had already ended when the page opened, and one notification only, even with several tabs
- Only while an Oxydeck page is open, even in the background: there are no push notifications
- They need a secure context: Oxydeck over `https://`, or opened on the same machine (`localhost`, `127.0.0.1`)
- Each account only hears of the instances it can see. Oxydeck reads the last finished downloads only while a page has
  asked within the last 150 seconds

Nothing leaves the browser: these are not ntfy or webhook notifications.

## Settings

For global admins, shared by every account.

| Setting | Choices | Default |
|---|---|---|
| Refresh interval | 2, 5, 10 or 30 seconds | `OXYDECK_POLL_SECS`, 5 seconds |
| Check GitHub for new versions | on or off | on |
| Disk warning, amber | 1 to 99 % free | 15 % |
| Disk critical, red | 1 to 99 %, below the warning | 5 % |
| OpenID Connect sign-in | see [Accounts and sign-in](accounts.md#openid-connect-sign-in) | environment variables |

The interval applies to readings, pages and charts without a restart; an open page takes it at its next load.

## Menu and messages

On a computer, the side menu collapses to its icons. Under 860 px wide, a button at the top left opens it over the page;
tapping beside it or pressing Escape closes it. Nothing sits at the bottom of the screen, where phone browsers keep their
own buttons. A dot on that button means a new Oxydeck version is out.

Confirmations and errors appear at the bottom right, with a circled check or cross, and slide in from the right edge.

## New versions

Oxydeck points out a newer SABnzbd or qBittorrent next to the installed version, and its own in the menu, for global
admins. It installs nothing. It asks GitHub at most every 6 hours per software, or 30 minutes after a failure; the
request says nothing about the installation. If `api.github.com` can't be reached, only the installed version shows.
Turning the check off in Settings stops every request to GitHub.

## Known limitations

- OpenID Connect groups are read at sign-in: leaving a group takes effect at the next sign-in
- Turning OpenID Connect off does not end open sessions, which last up to 12 hours
- The state of a queued download is the software's raw word, in English
- After a change of units or interval, an open page keeps the old one until it reloads
- Browser notifications only work while a page is open, over `https://` or on the same machine
- The ten languages other than English and French have not been reviewed by native speakers
- The two fonts have no Cyrillic: Ukrainian uses the system font, titles included
- Deleting and retrying go one at a time, except SABnzbd's "Clear queue"
- SABnzbd fetches the NZB after accepting the link: a wrong address shows up as a failure in its history
- qBittorrent does not say why it refuses a link: invalid or already there
- A phone wider than 860 px in landscape keeps the side menu
