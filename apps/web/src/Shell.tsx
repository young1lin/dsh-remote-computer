import { useEffect, useRef, useState, useSyncExternalStore, type ReactNode } from 'react';
import { api, messageOf } from './api';
import { useT, type MessageKey } from './i18n';
import { Preferences } from './Preferences';
import { HubLink } from './navigation';
import { Brandmark } from './Brandmark';
import { chordAction, isSidebarShortcut, shortcutHint, shortcutKeys } from './shortcut';
import type { Transport } from './transport';

// The shell of every signed-in page, on the geometry of the DSH web GUI (DeepSeek Harness 0.2.3-alpha.3 at
// 841f76d3c5, read from its stylesheets; the values live in styles.css): the sidebar column of
// ui-layout AppFrame.module.css (.sidebarCol) filled like ui-sidebar SidebarRoot.module.css (.root, .logoRow,
// .brandName, .panelRow, the 240px expanded column), the account row of ui-settings-account
// AccountMenu.module.css (.trigger, .avatar), and the content column (.centerCol) holding a page head and a
// page body on ui-plugin-manager PluginManagerPage.module.css (.pageHead, .pageHeading, .pageTitle, .pageIntro,
// .toolbar, .pageBody, the 960px column). One sign-out for every page (the Hub's logout, then the session is
// read again). No inline style (the Hub's CSP is 'self' only).

/** The pages of the sidebar, in its order. */
export type Page = 'machines' | 'usage' | 'security' | 'users' | 'activity';

export interface ShellProps {
  page: Page;
  /** The signed-in session the sidebar names; an administrator also gets the Users and Activity rows. */
  session: { account: string; admin: boolean };
  transport: Transport;
  onSignedOut: () => void;
  /** The page title in DSH's page head; without it the children own the whole column. */
  title?: string;
  /** The line under the title (DSH .pageIntro, 13/20, secondary). */
  intro?: ReactNode;
  /** The page's own controls at the trailing end of the head (DSH .toolbar). */
  actions?: ReactNode;
  /** The column is exactly the viewport and the children scroll inside it (a page without a head). */
  fill?: boolean;
  /** No second factor is set up: every page but Sign-in security is locked until the account has an authenticator
   *  app or a passkey (owner rule of 2026-12-03 20:35). */
  locked?: boolean;
  children: ReactNode;
}

/** The icons of the sidebar rows, drawn like the shell's outline icons (16px, currentColor, decorative). */
const stroke = { fill: 'none', stroke: 'currentColor', strokeWidth: 1.5, strokeLinecap: 'round', strokeLinejoin: 'round' } as const;

function IconMachines() {
  return (
    <svg viewBox="0 0 16 16" width="16" height="16" aria-hidden="true" {...stroke}>
      <rect x="2" y="3" width="12" height="8" rx="2" />
      <path d="M6 13.5h4" />
    </svg>
  );
}

function IconUsage() {
  return (
    <svg viewBox="0 0 16 16" width="16" height="16" aria-hidden="true" {...stroke}>
      <path d="M3 13V9M6.3 13V6.5M9.7 13V8M13 13V3" />
    </svg>
  );
}

function IconUsers() {
  return (
    <svg viewBox="0 0 16 16" width="16" height="16" aria-hidden="true" {...stroke}>
      <circle cx="6" cy="5.5" r="2.5" />
      <path d="M1.5 13.5c0-2.5 2-4 4.5-4s4.5 1.5 4.5 4" />
      <path d="M10.5 3.2a2.5 2.5 0 0 1 0 4.6M12 9.8c1.5.5 2.5 1.8 2.5 3.7" />
    </svg>
  );
}

function IconActivity() {
  return (
    <svg viewBox="0 0 16 16" width="16" height="16" aria-hidden="true" {...stroke}>
      <path d="M2 3h11M2 6h5M2 9h3M2 12h3" />
      <circle cx="11" cy="10.5" r="3.5" />
      <path d="M11 8.5v2l1.3.8" />
    </svg>
  );
}

function IconSecurity() {
  return (
    <svg viewBox="0 0 16 16" width="16" height="16" aria-hidden="true" {...stroke}>
      <path d="M8 2l5 2v4c0 3-2 5-5 6-3-1-5-3-5-6V4z" />
      <path d="M6 8l1.5 1.5L10.5 6.5" />
    </svg>
  );
}

function IconSignOut() {
  return (
    <svg viewBox="0 0 16 16" width="16" height="16" aria-hidden="true" {...stroke}>
      <path d="M6.5 3.5H4a1 1 0 0 0-1 1v7a1 1 0 0 0 1 1h2.5" />
      <path d="M10.5 5.5 13 8l-2.5 2.5" />
      <path d="M13 8H6.5" />
    </svg>
  );
}

// A row's label is a key of the `shell` texts (src/locales), put into words at render time.
const NAV: { page: Page; href: `/${Page}`; label: MessageKey; icon: ReactNode; admin?: true }[] = [
  { page: 'machines', href: '/machines', label: 'shell.nav_machines', icon: <IconMachines /> },
  { page: 'usage', href: '/usage', label: 'shell.nav_usage', icon: <IconUsage /> },
  { page: 'security', href: '/security', label: 'shell.nav_security', icon: <IconSecurity /> },
  { page: 'users', href: '/users', label: 'shell.nav_users', icon: <IconUsers />, admin: true },
  { page: 'activity', href: '/activity', label: 'shell.nav_activity', icon: <IconActivity />, admin: true },
];

/** The wordmark above the panel of the sign-in and registration pages and at the top of the sidebar: the
 *  product's mark (`Brandmark`, the favicon's drawing) and its name. */
export function Brand() {
  return (
    <span className="brand">
      <Brandmark />
      <span className="brandname">Remote Computer</span>
    </span>
  );
}

/** The tag of a page opened over plain http on localhost: the connection to the Hub is not encrypted. */
export function LoopbackBadge({ transport }: { transport: Transport }) {
  const t = useT();
  if (transport.kind !== 'dev-loopback') return null;
  return (
    <span className="badge" title={t('shell.loopback_title')}>{t('shell.loopback_badge')}</span>
  );
}

/** The online state of a row as the shell's StateDot: a 10px slot painting one 6px core. */
export function StatusDot({ state }: { state: 'ok' | 'off' }) {
  return <span className={'sdot' + (state === 'ok' ? ' ok' : '')} aria-hidden="true" />;
}

const narrow = window.matchMedia('(max-width: 767px)');
/** What `src/shortcut.ts` reads the platform from: the chord's primary modifier depends on it. */
const platform = navigator.platform || navigator.userAgent;
const sidebarKey = 'drc.sidebar';
const widthKey = 'drc.sidebar.width';
const widths = [192, 216, 240, 264, 288, 312, 336] as const;
function subscribeViewport(listener: () => void) {
  narrow.addEventListener('change', listener);
  return () => narrow.removeEventListener('change', listener);
}

function IconPanel({ mobile }: { mobile: boolean }) {
  return (
    <svg viewBox="0 0 16 16" width="16" height="16" aria-hidden="true" {...stroke}>
      {mobile ? <path d="M2.5 4h11m-11 4h11m-11 4h11" /> : <><rect x="2" y="2.5" width="12" height="11" rx="2" /><path d="M6.5 3v10" /></>}
    </svg>
  );
}

export function Shell({ page, session, onSignedOut, title, intro, actions, fill, locked = false, children }: ShellProps) {
  const t = useT();
  const mobile = useSyncExternalStore(subscribeViewport, () => narrow.matches);
  const drawer = useRef<HTMLDialogElement>(null);
  const [collapsed, setCollapsed] = useState(() => {
    try { return localStorage.getItem(sidebarKey) === 'collapsed'; } catch { return false; }
  });
  const [widthIndex, setWidthIndex] = useState(() => {
    try {
      const stored = localStorage.getItem(widthKey);
      const index = widths.findIndex((width) => String(width) === stored);
      return index < 0 ? 2 : index;
    } catch { return 2; }
  });
  const drag = useRef<{ x: number; widthIndex: number } | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  function setSidebarCollapsed(next: boolean) {
    setCollapsed(next);
    try { localStorage.setItem(sidebarKey, next ? 'collapsed' : 'expanded'); } catch { /* Storage is optional. */ }
  }

  function toggleSidebar() {
    setSidebarCollapsed(!collapsed);
  }

  // The sidebar's chord, bound as DSH binds its own on the web (src/shortcut.ts): Ctrl+Alt+B (Cmd+Alt+B on
  // macOS) on the page and inside editable regions, passing while another modal is open. The drawer of a
  // narrow window is this sidebar's own modal: the chord opens and closes it. A modal nested in the
  // drawer (the settings dialog) counts as another modal, so the chord passes rather than closing the
  // drawer around it and leaving that modal open but unpainted.
  useEffect(() => {
    function onKeydown(event: KeyboardEvent) {
      if (!isSidebarShortcut(event, platform)) return;
      const otherModalOpen = Array.from(document.querySelectorAll('dialog[open], [role="dialog"][aria-modal="true"]')).some((modal) => modal !== drawer.current);
      const action = chordAction({ mobile, collapsed, drawerOpen: drawer.current?.open ?? false, otherModalOpen });
      if (action === 'pass') return;
      event.preventDefault();
      if (action === 'collapse' || action === 'expand') {
        setSidebarCollapsed(!collapsed);
      } else if (action === 'close-drawer') {
        drawer.current?.close();
      } else {
        drawer.current?.showModal();
      }
    }
    document.addEventListener('keydown', onKeydown);
    return () => document.removeEventListener('keydown', onKeydown);
  }, [mobile, collapsed]);

  function resizeSidebar(index: number) {
    const next = Math.max(0, Math.min(widths.length - 1, index));
    if (next === widthIndex) return;
    setWidthIndex(next);
    try { localStorage.setItem(widthKey, String(widths[next])); } catch { /* Storage is optional. */ }
  }

  async function signOut() {
    setBusy(true);
    setError(null);
    try {
      await api.logout();
      onSignedOut();
    } catch (caught) {
      setError(messageOf(caught, t));
      setBusy(false);
    }
  }

  const toggleLabel = t(mobile ? 'shell.close_navigation' : collapsed ? 'shell.expand_sidebar' : 'shell.collapse_sidebar');
  const sidebar = (
    <>
      <div className="sidebar-head">
        <Brand />
        <button
          type="button"
          className="shell-control sidebar-toggle"
          aria-label={toggleLabel}
          title={mobile ? toggleLabel : `${toggleLabel} (${shortcutHint(platform)})`}
          aria-keyshortcuts={mobile ? undefined : shortcutKeys(platform)}
          aria-expanded={mobile ? undefined : !collapsed}
          aria-controls="hub-navigation"
          onClick={mobile ? () => drawer.current?.close() : toggleSidebar}
        >
          {mobile ? <span aria-hidden="true">×</span> : <IconPanel mobile={false} />}
        </button>
      </div>
      <nav id="hub-navigation" className="sidenav" aria-label={t('shell.product')}>
        {NAV.filter((item) => !item.admin || session.admin).map((item) => {
          // A locked row stays a link to its page (that page then explains the lock) but is marked disabled and
          // leaves the tab order; the row of the open page keeps its active fill, as a disabled selected item does.
          const disabled = locked && item.page !== 'security';
          return (
            <HubLink
              key={item.page}
              className="navitem"
              href={item.href}
              aria-current={page === item.page ? 'page' : undefined}
              aria-disabled={disabled || undefined}
              tabIndex={disabled ? -1 : undefined}
              aria-label={t(item.label)}
              title={disabled ? t('shell.locked_hint') : t(item.label)}
              onClick={() => drawer.current?.close()}
            >
              <span className="navicon" aria-hidden="true">{item.icon}</span>
              <span className="navlabel">{t(item.label)}</span>
            </HubLink>
          );
        })}
      </nav>
      <div className="sidefoot">
        <Preferences
          account={<>
            <span className="avatar" aria-hidden="true">{session.account.slice(0, 1).toUpperCase()}</span>
            <span className="accountcopy">
              <span className="accountname">{session.account}</span>
              <span className="accountrole">{session.admin ? t('shell.role_admin') : t('shell.role_member')}</span>
            </span>
          </>}
          signOut={<>
            <button type="button" className="secondary signout" onClick={signOut} disabled={busy}>
              <IconSignOut />
              {t('shell.sign_out')}
            </button>
            {error && <p className="error" role="alert">{error}</p>}
          </>}
        />
      </div>
    </>
  );

  return (
    <div className={'shell app' + (fill ? ' fill' : '')} data-sidebar-collapsed={!mobile && collapsed || undefined} data-sidebar-width={mobile ? undefined : widths[widthIndex]}>
      {mobile ? (
        <>
          <header className="mobile-bar">
            <button type="button" className="shell-control" aria-label={t('shell.open_navigation')} aria-haspopup="dialog" onClick={() => drawer.current?.showModal()}>
              <IconPanel mobile />
            </button>
            <span>{t('shell.product')}</span>
          </header>
          <dialog
            ref={drawer}
            className="mobile-drawer"
            aria-label={t('shell.open_navigation')}
            onClick={(event) => {
              if (event.target === event.currentTarget) event.currentTarget.close();
            }}
          >
            <div className="sidebar">{sidebar}</div>
          </dialog>
        </>
      ) : (
        <div className="desktop-sidebar">
          <aside className="sidebar">{sidebar}</aside>
          {!collapsed && <div
            className="sidebar-resize"
            role="separator"
            tabIndex={0}
            aria-label={t('shell.resize_sidebar')}
            aria-orientation="vertical"
            aria-valuemin={widths[0]}
            aria-valuemax={widths[widths.length - 1]}
            aria-valuenow={widths[widthIndex]}
            aria-controls="hub-navigation"
            onPointerDown={(event) => {
              if (event.button !== 0) return;
              drag.current = { x: event.clientX, widthIndex };
              event.currentTarget.setPointerCapture(event.pointerId);
            }}
            onLostPointerCapture={() => { drag.current = null; }}
            onPointerMove={(event) => {
              if (!drag.current) return;
              resizeSidebar(drag.current.widthIndex + Math.round((event.clientX - drag.current.x) / (widths[1] - widths[0])));
            }}
            onKeyDown={(event) => {
              const targets: Record<string, number | undefined> = {
                ArrowLeft: widthIndex - 1, ArrowRight: widthIndex + 1, Home: 0, End: widths.length - 1,
              };
              const index = targets[event.key];
              if (index === undefined) return;
              event.preventDefault();
              resizeSidebar(index);
            }}
          />}
        </div>
      )}
      <main className="main" tabIndex={-1}>
        {title !== undefined && (
          <header className="pagehead">
            <div className="pageheading">
              <h1>{title}</h1>
              {intro !== undefined && <p className="pageintro">{intro}</p>}
            </div>
            {actions !== undefined && <div className="pageactions">{actions}</div>}
          </header>
        )}
        <div className={title !== undefined ? 'pagebody' : 'pagefill'}>{children}</div>
      </main>
    </div>
  );
}
