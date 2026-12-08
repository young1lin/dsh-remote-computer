# The favicon of the Hub web app: a monitor showing an orca (2026-12-08)

A small change, noted briefly. The tab of the Hub's web app showed the browser's default globe:
`apps/web/index.html` named no icon and the Hub answered the conventional `/favicon.ico` with its
plain 404 (the static-route test even listed that address among the 404s).

The drawing was chosen by the owner in four rounds, each on rendered candidates: a monitor on the
brandmark tile (a machine, not DSH); DSH's own whale on the tile (DSH, not remote); the tile as a
screen with DSH's whale in it (remote and DSH, but the lead's drawing); and finally a draft the owner
had made with another assistant, a monitor with a bezel whose screen shows an orca. The owner
compared the last two and found the draft clearly better; the draft is what the repository holds.

## What changed

- `apps/web/public/favicon.svg` is the drawing, and `apps/web/public/favicon.ico` is the same drawing
  rasterized at 16, 20, 24, 32, 48, 64, 128 and 256 px (31,466 bytes: 32-bit BMP entries up to 48 px,
  PNG entries above). Vite copies both to the root of `dist/`, so the Hub serves `/favicon.ico` and
  `/favicon.svg` as files of the built app (`crates/hub/src/web.rs`): `image/x-icon` and
  `image/svg+xml`, `no-cache`, and no CSP, which goes with HTML answers only; the CSP already admits
  `img-src 'self'`.
- `index.html` names both: the `.ico` with its sizes, the SVG with `type="image/svg+xml"` and
  `sizes="any"`. Chromium and Firefox load the SVG (sharp at 125 and 150 %, and it follows the
  browser theme); Safari and anything that asks for `/favicon.ico` without reading the page get the
  `.ico`, which is that drawing pixel for pixel.
- Tests: `web.rs` gains `the_favicon_is_served_as_a_file_of_the_dist_root` (the types, the icon
  directory signature, the 32-unit grid and the dark-theme rule of the SVG, the first curve of the
  orca's body, `no-cache`, no CSP), and the static-route test of `crates/hub/tests/accounts.rs`
  moves `/favicon.ico` from its 404 list to a served list with `/favicon.svg`.
- Nothing changes for a relayed machine: its page under `/m/<machine-id>` is DSH's own and keeps
  DSH's icon, the whale alone; the favicon belongs to the Hub's own pages, as `index.html` does.

## The mark, and why this one

A monitor with a bezel and a stand, on a 32-unit grid, its lit screen showing an orca with the white
belly, the eye patch and the raised tail of the whale of DeepSeek Harness. The tab of the Hub says a
remote computer and DSH in one glance. The orca is drawn for this icon (the draft's own paths, copied
whole by a script that reads the draft file); it is not the path of DSH's favicon, and it does not
carry DSH's eye, which sits inside its whale's white eye patch.

- Geometry, as in the draft: the frame a rounded rectangle 28 x 22 at (2, 2) with a radius of 4; the
  stand a 4-wide neck from y = 23 and a rounded foot from x = 9.5 to 22.5 down to y = 30; the screen
  23 x 17 at (4.5, 4.5) with a radius of 1.75, a bezel of 2.5; the whale in a group moved by
  (0.64, 0.52) and scaled 0.96, its body, belly and eye patch three paths.
- Colors: the frame and the whale `#0f1115` (`--dsw-static-neutral-bluish-1000`), the screen and the
  whale's patches `#ffffff` (`--dsw-static-neutral-bluish-00`) in the light theme; under
  `prefers-color-scheme: dark` the two are exchanged (`#f9fafb` and `#0f1115`), as the brandmark does
  in the app. The `.ico` cannot follow the theme and carries the light drawing.

What the comparison showed (`.local/verify/favicon/`, not committed: `whale-candidates.png`,
`picks-1x.png`, `picks-2x.png`, `d-variants.png`, `compare-gpt.png`):

- A bezel and a lit screen read as hardware at every size; the lead's solid screen with the whale
  knocked out read as a tile with a stand, and its whale was white in the light theme.
- The whale kept its own color in the draft (black in the light theme), which is the black whale the
  owner had asked for from the start.
- The draft's orca keeps DSH's whale's features with a body, a belly line and a tail of its own; the
  owner prefers it to DSH's whale, whose eye sits in the white patch. The lead had held that a copy
  of DSH's own path was the more faithful mark; the owner overruled it, and the favicon does not need
  to be DSH's logo: a machine's own DSH tab already carries that.
- Cost accepted with the choice: the bezel leaves the whale about 60 % of the icon's width, so at
  16 px on a 100 % display the screen shows a shape rather than a whale; the frame, the screen and
  the stand still read as a monitor there, and the whale is plain from the 32 px layer up.

## Verification

Working directory at the repository root, on top of `15dc3e0` with these files uncommitted.

- The SVG in the repository was written by a script that reads the draft and copies each path whole
  (it fails if a path is not found verbatim in the result); the frame, the stand, the screen, the
  group transform and the three whale paths are the draft's numbers.
- Rendering: the drawing was rasterized by Edge (puppeteer-core, Skia), the way a browser
  rasterizes an SVG favicon, at every size in both themes, at 1x in simulated light and dark tab
  strips, and at a 200 % device scale (`preview.png`, `preview-200-percent.png`).
- The `.ico` file: parsed in Node (an icon directory of type 1, eight contiguous entries, every BMP
  entry a 40-byte `BITMAPINFOHEADER` with twice the height, one plane, 32 bpp, no compression, the
  expected length; every PNG entry's IHDR the size of its directory entry), and every entry compared
  with a fresh render of the SVG's light drawing at the same size: identical at all eight sizes. An
  `<img>` of the whole file is not a valid comparison (the browser picks one frame and scales it),
  which is how the first comparison of the first round reported differences.
- Windows: `System.Drawing.Icon` decodes 16 to 128 with the opaque and transparent pixel counts of
  the file itself (16 px: 152 opaque, 87 transparent, the rest antialiased). Asked for 256 it
  returns the 128 entry, which is .NET's lookup over PNG entries, not the file; the 256 entry is
  the PNG the browser decoded.
- Chromium, with `index.html` served from a fake origin that records its requests, asks for
  `/favicon.svg` and `/favicon.ico`. The same origin sent the Hub's CSP on both answers: the page's
  own inline style and script were blocked (the policy was active), and the SVG image still rendered
  with its own `<style>` (15,197 white and 25,730 `#0f1115` pixels of the 256 px square).
- `node scripts/verify-all.mjs --only web`: PASS (`node --test src/*.test.ts`, tsc, vite build; the
  log `.local/verify/20261208-132409/01-web.log`). `dist/` then holds `favicon.ico` (31,466 bytes,
  the hash of the file in `public/`), `favicon.svg` (2,465) and the `index.html` that names them.
- `node scripts/verify-all.mjs --only rust` with `DRC_WSL_DISTRO=Ubuntu` (the only WSL distribution
  on this machine; the script's default name is `Ubuntu-26.04`): PASS in 37 s
  (`.local/verify/20261208-132414/01-rust.log`). The Hub's unit tests: 142 passed, 1 ignored, among
  them `web::tests::the_favicon_is_served_as_a_file_of_the_dist_root`, which with the built `dist/`
  took the branch that reads the two files and the orca's path.
- The static-route integration test compiled and was run on its own with its output shown in the
  first round (`cargo test -p dsh-remote-hub --test accounts -j 4 the_web_app_is_served --
  --nocapture`): it prints `skipped: DRC_PG_URL is not set (in-memory Hub)` and returns before its
  assertions, so its favicon block has not executed on this machine. The router's static fallback
  (`crates/hub/src/router.rs`, `web::serve(request.uri().path(), ...)`) is the function the passing
  unit test calls.
- `node scripts/verify-all.mjs --only docs`: PASS on this record (run once more after this line was
  written).
- Deployment, on the owner's word of 2026-12-08 (the test server, once the drawing was switched):
  with the `dist/` the `web` gate had just built, the Hub was built in WSL
  (`cargo build --locked --release -p dsh-remote-hub -j 4`, on `15dc3e0` with these files
  uncommitted) and checked to embed `favicon.svg` and `favicon.ico` byte for byte before it left
  the machine (sha256 `0657668f...c60`, 14,565,600 bytes). The install script on the server checked
  the hashes of the incoming and of the running binary, kept the previous one as the rollback
  (`/usr/local/bin/dsh-remote-hub.pre-favicon-20261208T052848Z`), swapped it in under a restore
  trap, restarted the service, and compared the served files with the built ones. After it: the
  service active, `/healthz` 200 (version 0.1.8, PostgreSQL enabled), both host peers back; on the
  public TLS origin `/favicon.ico` and `/favicon.svg` answer 200 as `image/x-icon` and
  `image/svg+xml` with the sha256 of the built files, where `/favicon.ico` had answered 404.

## Review

Self-review; no independent review was run. The owner chose the drawing from rendered candidates.

- Blockers: none. Two public files of the built app, reached by the same fallback as `index.html`
  and the hashed assets; no route, check, header or secret of the Hub changes.
- The orca is the owner's draft, made for this icon; no third-party drawing is copied. DSH's own
  whale is not in the file (its path left with the third round), and the relayed pages keep DSH's
  icon untouched.
- The plugin's icon (`packages/dsh-plugin/icon.svg`, a line-drawn monitor) is not changed: it sits
  inside DSH's own sidebar. It now shares the monitor with the favicon, which is the intended
  kinship.
- `no-cache` is a file under its own name, as `theme-init.js` is: the browser asks again on the
  next navigation and the Hub sends 31 KB with no validator to compare. Left as it is: a favicon is
  fetched per navigation at most, and the conventional `/favicon.ico` address cannot carry a hash.
  An ETag on unhashed files would be a separate, general change.
- Not verified: the favicon block of the integration test (above). Safari was not available here;
  it reads the `.ico`, whose entries are proven. The deployment is the owner's test server only:
  nothing was pushed to a git remote, released or published.

## Not covered

- No `apple-touch-icon` and no web manifest: the Hub is not installed as an app, and Safari's own
  icon for a home-screen shortcut is a page screenshot.
- The generator that rasterizes the SVG into the `.ico` (Node, the browser's canvas, a hand-written
  icon container) lives in the owner's local folder, not in the repository; the drawing is the
  committed SVG, and any SVG-to-ICO converter run on it at the sizes above gives the same icon.
