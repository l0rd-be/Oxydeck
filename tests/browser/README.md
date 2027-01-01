# Browser tests

They open the demo in Chromium, as on a computer, and in WebKit, as on an iPhone, and use it: signing in, the dashboard,
the torrents, the history, the search of the indexers, the settings. Rust and Node 20 or later are needed.

```sh
cd tests/browser
npm ci
npx playwright install --with-deps chromium webkit
npx playwright test                     # both
npx playwright test --project=phone     # one of them: computer or phone
npx playwright test search --headed     # one file, in a window
OXYDECK_TEST_SLOW=800 npx playwright test --headed   # with a pause of 800 ms before each action, to follow them
```

- They start a demo of their own on port 8180, with its fake servers from 8185 on and its database in
  `target/browser-tests`: yours can stay open
- `OXYDECK_TEST_URL=http://…` tests a demo that already runs. The tests send a download to it, pause one and resume it
- Under WSL, Node has to be installed in Linux too: `which node` must not start with `/mnt/c`, as the one of Windows cannot
  work in a folder of Linux
- After a failure, `npx playwright show-trace` opens the trace kept in `test-results`
- Safari on a real iPhone also differs by its address bar and its touches: these tests do not replace a phone
