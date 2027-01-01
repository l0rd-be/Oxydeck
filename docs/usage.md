# Using Oxydeck

Only what the pages do not say by themselves is written here.

![The dashboard: total speeds, a chart of the last 15 minutes and one row per instance](screenshots/dashboard.png)

## First run

1. Open Oxydeck in a browser
2. Create the admin account. Do it before making the address public: see [Security](security.md)
3. Add a first instance, or skip this step

| Software | Address | Credentials |
|---|---|---|
| SABnzbd | the address of its web interface | the full API key, not the NZB key |
| qBittorrent 4 or 5 | the address of its web UI | the username and password of that UI |

"Test" checks the connection without saving anything. With no instance set up, Dashboard and Instances show
the same empty screen, with an "Add an instance" button.

After a sign-in that qBittorrent refuses (wrong username or password), Oxydeck stops asking, so that qBittorrent does
not ban its address. It asks again once the instance is saved again, even unchanged, or when Oxydeck restarts.

## Dashboard

- The chart adds up every connected instance. It takes less room when nothing has moved over the whole period
- On every chart, where the two curves run together, one of them is in dashes
- **Overview**: what is left to receive, and when it should end at the current speed. The instances work side by side,
  so the slowest one decides
- "Recent failures" are the downloads that failed in SABnzbd in the last 24 hours, read once a minute, and the torrents
  qBittorrent has in error now
- Under "Queued", the bar is the share of the queue already received
- The version of an instance is on its page. The dashboard only shows a newer one, under the name

## Instance page

![The page of a qBittorrent instance: speeds, limits, chart and disk space](screenshots/instance.png)

- **Speed limits**: download, and upload for qBittorrent, from presets or typed in; Enter in the field applies the
  typed value. A limit in force shows as a badge, whose cross removes it at once, without confirmation
- **Alternative limits**: qBittorrent holds a second pair of speed limits, written under the switch; "Edit" sets it
  without putting it in force. The switch puts it in force, or goes back to the usual one. While it is on, the limits shown
  and set here are those of the second pair, and the usual ones are kept. At first, qBittorrent sets it to 10 KiB/s
- **Warnings**: SABnzbd keeps a list of what goes wrong, such as a refused server or a full disk. Their number shows
  here, and a bell on the dashboard: both open the list, addresses cut down to their host. Clearing it empties the one of
  SABnzbd too. Only a global admin sees them: they can name a folder or an address of the server
- **Disk space**: SABnzbd gives the disk size; qBittorrent does not, so type it under "Edit", otherwise only the free
  space shows, without alerts
- **After the queue**: how full the disk will be once the queue is received, and when, at the speed of the moment.
  The figure turns amber or red when what will be left crosses a disk threshold, or when the queue does not fit; its
  sign says why under the pointer
- **Chart**: drag over it, with the pointer or a finger, to zoom on a stretch of time. The chart stops refreshing while
  zoomed; double-click to come back, or "Zoom out" on a phone
- **Queue**, for SABnzbd: the first 50 downloads, and "Clear queue"
- **History**, for SABnzbd: what has ended or failed. See [History](#history)
- **Torrents**, for qBittorrent: every torrent it holds, complete or not. See [Torrents](#torrents)

| | SABnzbd | qBittorrent |
|---|---|---|
| Priority | low, normal, high, force | minimal, normal, maximal |
| Requirement | none | queueing enabled in qBittorrent, torrent not complete |

The priority button shows the level by its icon and its color. It opens a gauge: drag it, or touch the turtle or the hare
to go to either end. The choice is sent when the gauge closes.

qBittorrent has no levels, only an order: maximal puts the torrent first, minimal last, and normal takes it one place away
from the end it was at. With two torrents, there is nothing in between.

SABnzbd resumes on its own a paused download whose priority changes.

### Torrents

![The torrents of a qBittorrent instance, with the priority gauge of one of them open](screenshots/torrents.png)

- Torrents to download come first, in the order of qBittorrent, then those that seed, most recent first, then the paused
  ones. A complete torrent stays in the list until it is removed from qBittorrent
- Under its name is its state: "Waiting for data", "Fetching metadata", "Queued"… While it is "Checking", the striped
  bar shows how much of its data was checked, not received. A state that Oxydeck does not know keeps the raw word of the
  software
- Each one shows its ratio, what was sent since it was added, and its upload speed while it seeds. "∞" is a ratio too large for qBittorrent to give
- The choices beside the title show all of them, those to download ("Downloading"), the complete ones ("Seeding") or
  those stopped, complete or not ("Paused"), 50 per page
- The magnifier finds a torrent by a part of its name. "Filters" chooses categories, tags, trackers and statuses, among
  those that the torrents have, and stays open to choose others. Two choices of the same kind show the torrents that have
  one or the other; from one kind to another, the filters add up. The counts and the pages follow, and the address of the
  page keeps them. Those in force are under the title: touch one to remove it
- A tag is cut at 15 characters. Its whole name shows on hover, and in the list behind "+2"
- A complete torrent can be paused, resumed and deleted, but has no priority
- The three dots of a torrent hold what serves less often. "Check again" makes qBittorrent read its data again from the
  disk, after a disk problem for example: it asks first, since a large torrent takes a long time
- "Trackers and peers", in the same menu, helps to see why a torrent does not move: the state of each tracker, what it
  answered, and how many seeds and peers are connected. Of a tracker, only the host is shown, and a key it repeats in
  its answer is taken out. The addresses of the peers are not shown. From there, "Contact again" does not wait for
  their next turn; a paused torrent, which contacts none, does not offer it
- "Queued", here and on the dashboard, only counts what is still to download
- On a narrow screen, the list is folded under its title, with the number of torrents: touch the title to open it
- "Change the category" files a torrent, or a download waiting in SABnzbd, in another category of its instance. SABnzbd
  gives it the priority and the script of that category too. With automatic torrent management, qBittorrent also moves
  the files to the folder of the category
- On a narrow page, and for the queue of SABnzbd as well, all the actions of a row are in the menu of its three dots

## Adding a download

| Type | Accepted link | Files |
|---|---|---|
| Torrent, to qBittorrent | `magnet:`, or an `http` or `https` URL of a `.torrent` file | `.torrent`, 10 MB at most |
| NZB, to SABnzbd | an `http` or `https` URL of an NZB file | `.nzb`, 50 MB at most |

- One link, or up to 20 files, with an optional category from those of the instance
- Files are sent one after the other; a refused file turns red without stopping the others
- Oxydeck hands the link over and never opens it: see [Security](security.md)
- "Archive password", for SABnzbd only: what a protected archive needs to be unpacked. With several files, it goes with
  each of them. It is typed hidden; the eye shows it. Oxydeck hands it over without keeping it. In the history, the
  key beside "Retry" gives it to a download that failed
- A magnet pasted into "Add an NZB" switches the dialog to qBittorrent
- "Link sent" means the software accepted the link, not that the download succeeded

## Searching the indexers

![The search page: filters above the search field, then the results with their type, indexer, size, seeds and peers](screenshots/search.png)

Oxydeck searches through [Prowlarr](https://prowlarr.com) or [Jackett](https://github.com/Jackett/Jackett), which know
the indexers and their accounts. Add one or several of each in Settings, with their address and API key: they are all
searched together. Once there is one, "Search" appears in the menu of whoever can control an instance.

- A search is sent when asked for, never while typing: each one counts for the limits of the indexers. Both wait
  for the slowest of them, up to 50 seconds
- Torrents go to qBittorrent, NZBs to SABnzbd. Only what one of your instances can take is listed
- The type and the categories chosen before a search are asked of the indexers, which often give 100 results each: for a
  common word, choosing them first finds more
- After a search, the filters and the order apply at once to what was found, without asking the indexers again. The page
  says so when a choice goes beyond what was searched for. The first 200 results are shown
- The category is the one the indexer gives: some file everything under "Other"
- A least number of seeds or peers leaves the NZBs out, as they have none
- The results can be sent for 30 minutes, or until Oxydeck restarts. Until then, they come back with the search and its
  filters when you return to the page, in the same tab. Signing out forgets them
- With several Prowlarr or Jackett, "Indexer" chooses which ones are asked, and each result says which one gave it.
  With a type chosen, only those that give it are listed
- Jackett only finds torrents: NZBs need Prowlarr
- When an indexer does not answer, the page names it with Jackett. Prowlarr leaves it out without saying so: its own page
  tells which one fails
- An indexer set in two of them is asked twice, and its results come twice

## Deleting a download

Files stay on disk by default; "Delete the files already downloaded too" erases them for good, and is unticked each
time the dialog opens. SABnzbd's "Clear queue" follows the same rules and says what stayed queued, if anything did.

Tick several rows, or "Select all", then "Delete selection" to delete them together: while some are ticked, it takes the place of the filters. Shift and a click tick every row
from the last one ticked. "Select all" takes the rows shown, 50 at most, and what leaves the list, by a filter or another
page, is no longer ticked. The history of SABnzbd has no such boxes.

## History

On the page of a SABnzbd instance, under its queue. qBittorrent has none: its complete torrents are in its list.

- SABnzbd gives it once the page is there, then every 15 seconds. What it is still checking or unpacking is in it, with
  that state
- Under the name, the host a download came from: the tracker for qBittorrent, on its page too, and the indexer for
  SABnzbd. Only the host is shown, never the rest of the address, which often holds a personal key. SABnzbd knows no
  origin for a queued download, nor for an NZB sent as a file, as Sonarr and Radarr often do
- A SABnzbd failure keeps its reason and a "Retry" button. On success the download goes back to the queue and leaves
  the history; SABnzbd refuses if it has nothing left to resume from, and the row then stays
- "Clear history" empties the one of SABnzbd too, whatever the search shows. The files stay on the disk, and so does what
  is still being checked or unpacked. From version 4.3, SABnzbd keeps the rows in its archive. Sonarr and Radarr no
  longer find there what they have not imported yet

## Moving the columns

In the tables of the dashboard, the downloads, the history, the search, the instances and the accounts, drag the title of
a column to move it, or use the left and right arrow keys on it. The name stays first and the actions keep their place.
The browser remembers the order of each table.

## Folding the instances of the menu

With more than three instances, the title "Instances" of the side menu folds their list. The one whose page is open
stays. The browser remembers it.

## On a phone

- The dashboard says "Limits active" under the speed of an instance that has some: their values are on its page
- Touch a bell or a disk sign to read what is wrong, without leaving the page. The badge of a newer version answers the
  same way: a second touch opens GitHub
- Slide a finger along a chart to zoom on a stretch of time, then "Zoom out" to come back
- The choices of the torrents are icons, and all the actions of a row are in the menu of its three dots

## Language and units

Theme, main colour, language, units and rows per page belong to each account.
They are set under "My preferences", in the account menu.

- **Language**: Czech, Dutch, English, Finnish, French, German, Italian, Norwegian Bokmål, Polish, Spanish, Swedish
  and Ukrainian. "Automatic" takes the first of them among the browser's languages, otherwise English
- **Display name and password**: for an account created in Oxydeck only; an OpenID Connect account gets its name from
  the provider

| Units | Base | Example |
|---|---|---|
| MB, default | 1024 | 1.80 TB |
| MiB | 1024 | 1.80 TiB |
| MB | 1000 | 1.98 TB |

## Browser notifications

A switch in "My preferences", off by default. The browser asks for permission when it is switched on, never when a page
loads. The choice is kept by the browser, not by the account.

- One notification when a download completes ("Completed" for SABnzbd, 100 % for qBittorrent) or fails, with its name
  and instance. A click opens the instance
- Nothing for what had already ended when the page opened, and one notification only, even with several tabs
- Only while an Oxydeck page is open, even in the background: there are no push notifications
- They need a secure context: Oxydeck over `https://`, or opened on the same machine (`localhost`, `127.0.0.1`)
- Each account only hears of the instances it can see. Oxydeck reads the last finished downloads only while a page has
  asked within the last 150 seconds

Nothing leaves the browser. To be told without a page open, see below.

### By webhook

In Settings, for global admins: Oxydeck sends a request to an address of your choice, page open or not. It covers ntfy,
Discord, Gotify, Home Assistant and whatever else takes an HTTP request. "Send a test" sends a message with what is
typed, before it is saved.

- **A download is finished**, or **fails**. qBittorrent does not say that a torrent failed: only SABnzbd does. More than
  three at once on an instance make a single message, with their number
- **An instance goes offline**, after a minute without an answer, then comes back
- **A disk passes under a threshold**, those of "Disk space". Once per threshold, and again only once the free space has
  gone clearly back above it. The size of the disk must be known: type it in the form of a qBittorrent instance
- What happens while Oxydeck is stopped is not told

The body is yours to write, with `{title}`, `{message}`, `{instance}` and `{priority}`: 3 for news, 4 for a problem, 5 for
a disk almost full. If it is JSON, the values are written as JSON needs them; otherwise it leaves as plain text.

| Service | Address | Body |
|---|---|---|
| ntfy | `https://ntfy.sh` | `{"topic": "my-topic", "title": "{title}", "message": "{message}", "priority": {priority}}` |
| Discord | the address of the webhook | `{"content": "**{title}**\n{message}", "allowed_mentions": {"parse": []}}` |
| Gotify | `https://gotify.example.org/message`, with the header `X-Gotify-Key: …` | `{"title": "{title}", "message": "{message}", "priority": {priority}}` |
| Home Assistant | `https://ha.example.org/api/webhook/…` | `{"title": "{title}", "message": "{message}"}` |

- The messages are in the language of the admin who saved the settings
- An address that does not answer, or fails, is tried again after 10 seconds, then after a minute. A refusal is not
- The names of the downloads and of the instances go to that address: choose one you trust
- The address and the headers are encrypted in the database and never in the logs. The headers are never shown again; the
  address is, to global admins. Redirects are not followed

## Settings

For global admins, shared by every account.

| Setting | Choices | Default |
|---|---|---|
| Refresh interval | 2, 5, 10 or 30 seconds, plus the value of `OXYDECK_POLL_SECS` if it differs | `OXYDECK_POLL_SECS`, 5 seconds |
| Check GitHub for new versions | on or off | on |
| Contact the trackers of stuck torrents | on or off, see [Stuck torrents](#stuck-torrents) | off |
| Disk warning, amber | 1 to 99 % free | 15 % |
| Disk critical, red | 1 to 99 %, below the warning | 5 % |
| Notifications by webhook | see [By webhook](#by-webhook) | off |
| Search of the indexers | see [Searching the indexers](#searching-the-indexers) | not set |
| OpenID Connect sign-in | see [Accounts and sign-in](accounts.md#openid-connect-sign-in) | environment variables |

The interval applies to readings, pages and charts without a restart.

### Stuck torrents

qBittorrent may wait long before it contacts a tracker again. With this setting, Oxydeck asks it to for each torrent
that is running and receives nothing: after 5 minutes, then 30 minutes later, then once an hour for as long as it lasts.

- A torrent that is paused, queued, being checked, or complete is left alone
- qBittorrent then ignores the interval the tracker asks for. Some private trackers limit that: check their rules
- It applies to every qBittorrent instance. Restarting Oxydeck or editing an instance starts the wait afresh

## New versions

Oxydeck points out a newer SABnzbd or qBittorrent next to the installed version, and its own in the menu, for global
admins. It installs nothing. It asks GitHub at most every 6 hours per software, or 30 minutes after a failure; the
request says nothing about the installation. If `api.github.com` can't be reached, only the installed version shows.
Turning the check off in Settings stops every request to GitHub.

## Supported versions

| Client | Minimum | Tested |
|---|---|---|
| SABnzbd | 3.2 | 5.2 |
| qBittorrent | 4.1.4 | 5.3 |

"Tested" is the version of the [compose stack](../dev/README.md#compose).
"Minimum" comes from reading the API history of each client, not from a run: below it, a call Oxydeck makes is missing.
Versions in between are expected to work.
Tell us in an issue if one does not.

## Known limitations

- OpenID Connect groups are read at sign-in: leaving a group takes effect at the next sign-in
- After a change of units or interval, an open page keeps the old one until it reloads
- The two fonts have no Cyrillic: Ukrainian uses the system font, titles included
- Deleting and retrying go one at a time, except SABnzbd's "Clear queue"
- SABnzbd fetches the NZB after accepting the link: a wrong address shows up as a failure in its history
- qBittorrent does not say why it refuses a link: invalid or already there
- Pause and Resume of a qBittorrent instance act on every torrent: seeding stops too, and Resume also restarts
  the torrents that were stopped by hand
