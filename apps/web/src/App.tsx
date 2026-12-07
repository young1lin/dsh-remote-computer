import { useEffect } from 'react';
import { AdminActivityPage } from './pages/Activity';
import { AddMachinePage, PluginLinkPage, takeJoinLink } from './pages/AddMachine';
import { LoginPage } from './pages/Login';
import { MachinesPage } from './pages/Machines';
import { RegisterPage } from './pages/Register';
import { SecurityPage } from './pages/Security';
import { TwoStepNotice } from './pages/TwoStepNotice';
import { AdminTrafficPage } from './pages/Traffic';
import { UsagePage } from './pages/Usage';
import { UsersPage } from './pages/Users';
import { getBus } from './bus';
import { useSession } from './session';
import type { SignedIn } from './session';
import { useT } from './i18n';
import { classifyTransport } from './transport';
import { LoopbackBadge } from './Shell';

const transport = classifyTransport(window.location);

// A join link opened in a browser (/add#ticket=...) is read here, once, before anything else: the ticket is
// taken out of the address bar, and the app answers with the page that says where the link goes, without a
// session and without a call to the Hub.
const joinLink = takeJoinLink(window.location, window.history);

export function App() {
  if (joinLink) return <PluginLinkPage />;
  return <Routes />;
}

function Routes() {
  const { session, refresh } = useSession();
  const t = useT();
  const path = window.location.pathname.replace(/\/+$/, '') || '/';
  const anonymous = session.state === 'anonymous';

  // The app's own routes: /login and /register for an anonymous visitor, /machines (and /), /add, /usage and
  // /security for a session, and /users, /activity and /traffic for an administrator. A machine's own page is
  // reached through the Hub's /m/<machine-id>/ prefix, not here; every other path is the plain "no page" answer.
  useEffect(() => {
    if (session.state === 'loading') return;
    if (path === '/login' && session.state === 'signed-in') window.location.replace('/machines');
    if (path !== '/login' && path !== '/register' && anonymous) window.location.replace('/login');
  }, [path, session.state, anonymous]);

  // The bus's terminal refusal (a 401/403 on its re-auth probe) means the session ended: read it again, and the
  // redirect above returns to login. An anonymous session resets the bus for the next sign-in on this page load.
  useEffect(() => {
    if (session.state === 'anonymous') {
      getBus().reset();
      return;
    }
    if (session.state !== 'signed-in') return;
    return getBus().onState((state) => {
      if (state === 'closed-auth') refresh();
    });
    // refresh only bumps the session version; its identity is not a dependency.
  }, [session.state]);

  if (session.state === 'loading') {
    return <main className="shell boot"><p className="muted">{t('shell.loading')}</p></main>;
  }
  if (path === '/register') {
    return <RegisterPage transport={transport} />;
  }
  if (path === '/login' || anonymous) {
    return <LoginPage transport={transport} onSignedIn={refresh} />;
  }
  if (path === '/security') {
    return <SecurityPage transport={transport} session={session} onSignedOut={refresh} onChanged={refresh} />;
  }
  // No second factor yet: every other page is the notice that asks for one (owner rule of 2026-12-03 20:35).
  // The Hub refuses those pages' data anyway, so the page is not mounted at all.
  const admin = session.whoami.admin;
  if (!session.whoami.secondFactorOn && (path === '/machines' || path === '/' || path === '/add' || path === '/usage' || ((path === '/users' || path === '/activity' || path === '/traffic') && admin))) {
    const props = { session: session as SignedIn, transport, onSignedOut: refresh };
    // A locked page is titled like its sidebar row (the shell's own names).
    if (path === '/users') return <TwoStepNotice {...props} page="users" title={t('shell.nav_users')} />;
    if (path === '/activity') return <TwoStepNotice {...props} page="activity" title={t('shell.nav_activity')} />;
    if (path === '/traffic') return <TwoStepNotice {...props} page="traffic" title={t('shell.nav_traffic')} />;
    if (path === '/add') return <TwoStepNotice {...props} page="add" title={t('shell.nav_add')} />;
    if (path === '/usage') return <TwoStepNotice {...props} page="usage" title={t('shell.nav_usage')} />;
    return <TwoStepNotice {...props} page="machines" title={t('shell.nav_machines')} intro={<LoopbackBadge transport={transport} />} />;
  }
  const page = { transport, session, onSignedOut: refresh, onChanged: refresh };
  if (path === '/users' && admin) {
    return <UsersPage {...page} />;
  }
  if (path === '/activity' && admin) {
    return <AdminActivityPage {...page} />;
  }
  if (path === '/traffic' && admin) {
    return <AdminTrafficPage {...page} />;
  }
  if (path === '/add') {
    return <AddMachinePage {...page} />;
  }
  if (path === '/usage') {
    return <UsagePage {...page} />;
  }
  if (path === '/machines' || path === '/') {
    return <MachinesPage {...page} />;
  }
  return <main className="shell boot"><p className="muted">{t('signin.no_page', { path })}</p></main>;
}
