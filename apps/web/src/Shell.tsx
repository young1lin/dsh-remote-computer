import { useState, type ReactNode } from 'react';
import { api, messageOf } from './api';
import { useT, type MessageKey } from './i18n';
import { Preferences } from './Preferences';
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
export type Page = 'machines' | 'add' | 'usage' | 'security' | 'users' | 'activity' | 'traffic';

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

function IconAddMachine() {
  return (
    <svg viewBox="0 0 16 16" width="16" height="16" aria-hidden="true" {...stroke}>
      <rect x="2" y="3" width="12" height="8" rx="2" />
      <path d="M8 5.5v3M6.5 7h3" />
      <path d="M6 13.5h4" />
    </svg>
  );
}

function IconUsage() {
  return (
    <svg viewBox="0 0 16 16" width="16" height="16" aria-hidden="true" {...stroke}>
      <path d="M2 2.5v11h12" />
      <path d="M4.5 10 7 7l2 2 3.5-4.5" />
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
      <path d="M1.5 8h3l2-4.5 3 9 2-4.5h3" />
    </svg>
  );
}

function IconTraffic() {
  return (
    <svg viewBox="0 0 16 16" width="16" height="16" aria-hidden="true" {...stroke}>
      <path d="M2 13.5V8M6 13.5V4.5M10 13.5V6.5M14 13.5V2.5" />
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
const NAV: { page: Page; href: string; label: MessageKey; icon: ReactNode; admin?: true }[] = [
  { page: 'machines', href: '/machines', label: 'shell.nav_machines', icon: <IconMachines /> },
  { page: 'add', href: '/add', label: 'shell.nav_add', icon: <IconAddMachine /> },
  { page: 'usage', href: '/usage', label: 'shell.nav_usage', icon: <IconUsage /> },
  { page: 'security', href: '/security', label: 'shell.nav_security', icon: <IconSecurity /> },
  { page: 'users', href: '/users', label: 'shell.nav_users', icon: <IconUsers />, admin: true },
  { page: 'activity', href: '/activity', label: 'shell.nav_activity', icon: <IconActivity />, admin: true },
  { page: 'traffic', href: '/traffic', label: 'shell.nav_traffic', icon: <IconTraffic />, admin: true },
];

/** The wordmark above the panel of the sign-in and registration pages and at the top of the sidebar. */
export function Brand() {
  return (
    <span className="brand">
      <span className="brandmark" aria-hidden="true">DSH</span>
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

export function Shell({ page, session, transport, onSignedOut, title, intro, actions, fill, locked = false, children }: ShellProps) {
  const t = useT();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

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

  return (
    <div className={'shell app' + (fill ? ' fill' : '')}>
      <aside className="sidebar">
        <Brand />
        <nav className="sidenav" aria-label={t('shell.product')}>
          {NAV.filter((item) => !item.admin || session.admin).map((item) => {
            // A locked row stays a link to its page (that page then explains the lock) but is marked disabled and
            // leaves the tab order; the row of the open page keeps its active fill, as a disabled selected item does.
            const disabled = locked && item.page !== 'security';
            return (
              <a
                key={item.page}
                className="navitem"
                href={item.href}
                aria-current={page === item.page ? 'page' : undefined}
                aria-disabled={disabled || undefined}
                tabIndex={disabled ? -1 : undefined}
                title={disabled ? t('shell.locked_hint') : undefined}
              >
                <span className="navicon" aria-hidden="true">{item.icon}</span>
                <span className="navlabel">{t(item.label)}</span>
              </a>
            );
          })}
        </nav>
        <div className="sidefoot">
          <div className="account">
            <span className="avatar" aria-hidden="true">{session.account.slice(0, 1).toUpperCase()}</span>
            <span className="accountcopy">
              <span className="accountname">{session.account}</span>
              <span className="accountrole">{session.admin ? t('shell.role_admin') : t('shell.role_member')}</span>
            </span>
          </div>
          <button type="button" className="secondary signout" onClick={signOut} disabled={busy}>
            <IconSignOut />
            {t('shell.sign_out')}
          </button>
          <Preferences />
          {error && <p className="error" role="alert">{error}</p>}
        </div>
      </aside>
      <main className="main">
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
