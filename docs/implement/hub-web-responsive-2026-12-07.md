# Responsive Hub navigation and traffic inspection

## Scope and decisions

The Hub uses the interaction patterns in the installed DSH 0.2.2-rc.5 as a reference. The relevant
reference files are `AppFrame.tsx`, `SidebarRoot.tsx`, `AccountMenu.tsx`, `LanguageRow.tsx` and
`AppearanceRow.tsx` in the installed DSH packages. The Hub uses its own layout and forms. The
sibling directory in this workspace has no Git metadata or web client source.

- [Shell](../../apps/web/src/Shell.tsx) keeps a resizable desktop sidebar that collapses to an
  icon rail. Width and collapsed state are stored locally. Below 768 CSS pixels the navigation
  opens as a drawer. User actions are grouped under each account, and the traffic tables stack
  with visible field labels on narrow screens.
- [Navigation](../../apps/web/src/navigation.tsx) uses browser history for explicit Hub links.
  Direct URLs, browser back and forward, and modified clicks retain their normal behavior.
  Entry into a machine still follows its gateway URL as a document navigation.
- [Preferences](../../apps/web/src/Preferences.tsx) puts language and appearance under Settings.
  It is available from the account control and before sign-in. Follow system clears the stored
  override, so the next paint and open tabs resolve the operating system's setting.
- [TrafficSummary](../../apps/web/src/components/TrafficSummary.tsx) uses the totals already returned
  for Today, This month and All time. The card selection updates the browser and tunnel breakdown
  locally. The chart shows the last 24 hourly buckets or 30 daily buckets supplied by the Hub.
  The administrator rows and rollups are lifetime figures.
- The duplicate heading came from [Usage](../../apps/web/src/pages/Usage.tsx) and
  [TrendChart](../../apps/web/src/components/TrendChart.tsx) rendering the same caption. The trend
  chart now owns its heading and highlights the full selected bucket, including zero-volume buckets.
  [TrafficEcg](../../apps/web/src/components/TrafficEcg.tsx) maps chart position to its original
  sample and marks a held sample when the line spans a gap. Both plots expose the values in HTML.

## Verification and review

| Check | Result |
| --- | --- |
| `node scripts/verify-all.mjs --only docs,web` | Both gates passed. The web gate ran 76 tests, TypeScript and the production Vite build. Logs are under `.local/verify/`. |
| `cargo build -p dsh-remote-hub -j 4` | Built the Hub with the new web assets embedded. The compiler reported the two existing atomic method deprecation warnings. |
| Headless Chromium with a fresh Hub and disposable PostgreSQL | Ran at 1440 CSS pixels and in 390-pixel touch emulation. Verified sidebar resizing and collapse, drawer, back and forward without a document load, appearance and language, rollups, zero and nonzero historical chart buckets, mobile user actions, sign-out, and settings before sign-in. Verified a live connection to the test Hub's bus. Seeded PostgreSQL supplied the historical data. Deterministic binary samples exercised mouse and touch on nonzero live rates, the tunnel overlay, and the held-value marker. `.local/verify/hub-ui-responsive/browser-hover.log` records the browser run. |

Review scope is the Hub web client and its navigation. The existing login and role branches still
gate the same destinations. The scratch Hub refused account traffic before the authenticator was
enrolled. The layout breakpoint and collapsed width are UI defaults. The browser walk did not use
a physical phone, Firefox, Safari, or live relayed DSH traffic.

## Test deployment

The owner requested a preview on `test` on 2026-12-07. The web gate passed again and a locked Linux
release build embedded the current web assets. The service still reports Hub 0.1.7. The previous
executable was backed up and its checksum verified before the atomic replacement. The restarted
service reported healthy PostgreSQL access and both previously connected hosts returned.

The public TLS entry served the new HTML and the JS and CSS matched the local build byte for byte.
An anonymous traffic request returned 401. Deployment evidence is under
`.local/verify/hub-ui-test-deploy/`. The target's Hub topic records the rollback executable.

## Unified Usage navigation

In a follow-up, the owner approved one Usage entry and two scopes within the page. The default
`/usage` is personal. Administrators can use the in-page links to open `/usage?scope=all`; the
legacy `/traffic` URL resolves to that scope for administrators and to personal Usage for members.
The selected summary period carries across the two views. The visible scope owns the refresh timer
and only the personal view mounts the live chart. The existing member and administrator routes
authorize their respective data.

The Usage row uses a bar chart icon, Activity uses a list and clock, and Add a machine is a primary
action in the Machines header.

The web gate passed 76 tests, TypeScript and the production build. The rebuilt Hub was exercised
with a disposable PostgreSQL database in desktop Chromium and 390-pixel touch emulation.
The browser run verified the scope switch and its keyboard focus, browser history, the legacy
URL, the Machines action and the two sign-in gates. It confirmed that a member's page made no
administrator traffic request and that the server returned `403 admin_required` to a direct
member request. Evidence is under `.local/verify/hub-unified-usage/`. This follow-up was verified
locally.

## Hub 0.1.8

The Hub patch release includes the responsive shell, chart inspection, and unified Usage
navigation. It also carries the event bus and traffic accounting shipped in the 0.1.7 test build
since the previous public Hub tag. Its source tag uses the Hub release line described in
[`crates/hub/Cargo.toml`](../../crates/hub/Cargo.toml).

The traffic authorization test now assigns both fixture roles explicitly. In a fresh database,
the first account is promoted automatically, so a fixture created first needs to be demoted
after promoting the other fixture. The login test checks that `whoami` reports the role actually
assigned to its fixture.
