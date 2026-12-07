import { HubLink } from '../navigation';
import { useEffect, useState, type FormEvent } from 'react';
import { api, ApiError, messageOf, type AccountView, type AdminAccounts, type InvitationMethod } from '../api';
import { intlTag, useLocale, useT, type Locale, type MessageKey, type Translate } from '../i18n';
import type { Session } from '../session';
import type { Transport } from '../transport';
import { LoopbackBadge, Shell } from '../Shell';
import { ProveDialog } from './ProveDialog';

/** A moment in the reader's language (month, day, time). */
function when(ms: number, locale: Locale): string {
  return new Date(ms).toLocaleString(intlTag(locale), { month: 'short', day: 'numeric', hour: 'numeric', minute: '2-digit' });
}

/** The Hub's minimum, checked here too so a short password does not cost a proof. */
const MIN_PASSWORD_CHARS = 12;
/** The Hub's account names: 1-64 letters, digits, '.', '_' or '-', starting with a letter or digit. */
const ACCOUNT_NAME = /^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$/;

/** What the administrator asked for; kept while the proof dialog is open, then sent again once. A create and an invite
 *  name the method of their link, always: the page does not rely on the Hub's default. */
type Action =
  | { kind: 'create'; account: string; password: string; method: InvitationMethod }
  | { kind: 'password'; name: string; password: string }
  | { kind: 'reset'; name: string }
  | { kind: 'invite'; name: string; method: InvitationMethod }
  | { kind: 'admin'; name: string; admin: boolean }
  | { kind: 'disabled'; name: string; disabled: boolean }
  | { kind: 'delete'; name: string };

/** The link the page has just issued and shows once (the Hub answers a link once). `existing`: the account existed before
 *  the link, so a password set at the link replaces its old one. */
interface ShownLink {
  account: string;
  url: string;
  expiresAt: number;
  method: InvitationMethod;
  existing: boolean;
}

/** The words of an invitation link by what it lets the person do: the name of a row's action, what the proof dialog says
 *  issuing it is, and the hint of the new-account form under that choice. */
const LINK_WORDS: Record<InvitationMethod, { link: MessageKey; subject: MessageKey; hint: MessageKey }> = {
  passkey: { link: 'users.invitation_link_passkey', subject: 'users.subject_invite_passkey', hint: 'users.create_hint_passkeys' },
  password: { link: 'users.invitation_link_password', subject: 'users.subject_invite_password', hint: 'users.create_hint_password_link' },
};

/** The links an account's row offers: both where the Hub has passkeys, a password alone where it has none (there is no
 *  passkey to register, and the Hub refuses to issue such a link). */
const LINKS_WITH_PASSKEYS: InvitationMethod[] = ['passkey', 'password'];
const LINKS_WITHOUT_PASSKEYS: InvitationMethod[] = ['password'];

/** What the page says over the link it shows once: a passkey link registers one; a password link sets a password, which
 *  replaces the old one of an account that had one. */
function linkText(link: ShownLink): MessageKey {
  if (link.method === 'passkey') return 'users.invitation_text';
  return link.existing ? 'users.invitation_text_password_existing' : 'users.invitation_text_password';
}

/** What the page says after an account was created, by the link it got and whether the administrator set its password too. */
const CREATED: Record<InvitationMethod, { password: MessageKey; noPassword: MessageKey }> = {
  passkey: { password: 'users.notice_created_invite_or_password', noPassword: 'users.notice_created_invite' },
  password: { password: 'users.notice_created_password_link_or_password', noPassword: 'users.notice_created_password_link' },
};

/** What the proof dialog says the action is (a verb phrase the dialog completes). */
function subject(action: Action, t: Translate): string {
  switch (action.kind) {
    case 'create':
      return t('users.subject_create', { account: action.account });
    case 'password':
      return t('users.subject_password', { name: action.name });
    case 'reset':
      return t('users.subject_reset', { name: action.name });
    case 'invite':
      return t(LINK_WORDS[action.method].subject, { name: action.name });
    case 'admin':
      return action.admin ? t('users.subject_make_admin', { name: action.name }) : t('users.subject_make_member', { name: action.name });
    case 'disabled':
      return action.disabled ? t('users.subject_disable', { name: action.name }) : t('users.subject_enable', { name: action.name });
    case 'delete':
      return t('users.subject_delete', { name: action.name });
  }
}

/** The second factor of an account in words. */
function factorOf(account: AccountView, t: Translate): string {
  const passkeys = account.passkeys > 0 ? t(account.passkeys === 1 ? 'users.factor_passkeys_one' : 'users.factor_passkeys_other', { count: account.passkeys }) : null;
  if (account.totpEnabled && passkeys) return t('users.factor_both', { passkeys });
  if (account.totpEnabled) return t('users.factor_app');
  return passkeys ?? t('users.factor_none');
}

/** The machines only an account reaches, by the name they joined with. */
function machineNames(account: AccountView, t: Translate): string {
  return account.machines.map((machine) => machine.label || machine.machineId).join(t('users.list_separator'));
}

/**
 * The Users page (2026-12-05, administrators only; the first account of a Hub is one): every account, and what an
 * administrator does to another one - create it, with the invitation link of the administrator's choice (2026-12-06: a
 * passkey, or a password for a Hub reached at an IP address, where browsers refuse passkeys) and a password of its own
 * or none, overwrite its password, reset its second factor for a person who lost theirs, issue a new link of either kind
 * (not to a disabled account), make it an administrator or a member, disable or enable it, and delete it with the
 * machines only it reaches. The administrator's own account is changed on Sign-in security, and the Hub keeps at least
 * one administrator.
 *
 * Each change is sent first without a proof: the Hub checks the request (a name in use, the own account, the last
 * administrator) before it asks for one, so a refused change costs no proof. A 403 proof_required opens ProveDialog
 * for a single-use proof (a remembered one does not cover account management), and the change is sent once more.
 */
export function UsersPage({ transport, session, onSignedOut, onChanged }: { transport: Transport; session: Extract<Session, { state: 'signed-in' }>; onSignedOut: () => void; onChanged: () => void }) {
  const t = useT();
  const locale = useLocale();
  const whoami = session.whoami;
  const [list, setList] = useState<AdminAccounts | null>(null);
  const [creating, setCreating] = useState(false);
  const [newName, setNewName] = useState('');
  const [newPassword, setNewPassword] = useState('');
  // The administrator's choice of link for a new account; offered, and read, only where the Hub has passkeys.
  const [newMethod, setNewMethod] = useState<InvitationMethod>('passkey');
  const [editing, setEditing] = useState<{ name: string; mode: 'password' | 'delete' } | null>(null);
  const [draft, setDraft] = useState('');
  const [invitation, setInvitation] = useState<ShownLink | null>(null);
  const [pending, setPending] = useState<Action | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  async function load() {
    try {
      setList(await api.adminAccounts());
    } catch (caught) {
      setError(messageOf(caught, t));
    }
  }

  useEffect(() => {
    void load();
  }, []);

  const passkeysAvailable = list?.passkeysAvailable ?? whoami.passkeysAvailable;
  /** The link a new account gets: the administrator's choice where the Hub has passkeys, else a password (the Hub has no
   *  passkey to register, so it offers no choice). */
  const createMethod = passkeysAvailable ? newMethod : 'password';

  /** Sends the change and returns what the page then says (the `users` texts, filled with the Hub's answer). */
  async function send(action: Action): Promise<string> {
    switch (action.kind) {
      case 'create': {
        const made = await api.adminCreate(action.account, action.password || undefined, action.method);
        setCreating(false);
        setNewName('');
        setNewPassword('');
        // The link is shown by what the Hub says it is for, not by what was asked for.
        setInvitation({ ...made.invitation, account: made.account.name, existing: false });
        return t(made.account.hasPassword ? CREATED[made.invitation.method].password : CREATED[made.invitation.method].noPassword, { account: made.account.name });
      }
      case 'password':
        await api.adminPassword(action.name, action.password);
        setEditing(null);
        setDraft('');
        return t('users.notice_password_set', { name: action.name });
      case 'reset':
        await api.adminResetSecondFactor(action.name);
        return t('users.notice_reset', { name: action.name });
      case 'invite': {
        const issued = await api.adminInvitation(action.name, action.method);
        setInvitation({ ...issued, existing: true });
        return t('users.notice_invite', { name: action.name });
      }
      case 'admin':
        await api.adminSetAdmin(action.name, action.admin);
        return t(action.admin ? 'users.notice_admin' : 'users.notice_member', { name: action.name });
      case 'disabled':
        await api.adminSetDisabled(action.name, action.disabled);
        return t(action.disabled ? 'users.notice_disabled' : 'users.notice_enabled', { name: action.name });
      case 'delete': {
        const gone = await api.adminDelete(action.name);
        setEditing(null);
        const machines = gone.machinesRemoved.length;
        return machines > 0
          ? t(machines === 1 ? 'users.notice_deleted_machines_one' : 'users.notice_deleted_machines_other', { account: gone.deleted, count: machines })
          : t('users.notice_deleted', { account: gone.deleted });
      }
    }
  }

  async function run(action: Action) {
    setBusy(true);
    setError(null);
    setNotice(null);
    if (action.kind !== 'invite' && action.kind !== 'create') setInvitation(null);
    try {
      setNotice(await send(action));
      await load();
    } catch (caught) {
      if (caught instanceof ApiError && caught.code === 'proof_required') setPending(action);
      else setError(messageOf(caught, t));
    }
    setBusy(false);
  }

  function proved() {
    const action = pending;
    setPending(null);
    onChanged();
    if (action) void run(action);
  }

  const createProblem =
    newName.length > 0 && !ACCOUNT_NAME.test(newName)
      ? t('users.name_rule')
      : newPassword.length > 0 && [...newPassword].length < MIN_PASSWORD_CHARS
        ? t('users.password_min', { count: MIN_PASSWORD_CHARS })
        : null;
  // Either link gives the account its way in (a passkey, or a password it sets at the link), so a password here is optional.
  const createReady = ACCOUNT_NAME.test(newName) && createProblem === null;

  function create(event: FormEvent) {
    event.preventDefault();
    if (createReady && !busy) void run({ kind: 'create', account: newName, password: newPassword, method: createMethod });
  }

  function setPassword(event: FormEvent, name: string) {
    event.preventDefault();
    if ([...draft].length >= MIN_PASSWORD_CHARS && !busy) void run({ kind: 'password', name, password: draft });
  }

  function edit(name: string, mode: 'password' | 'delete') {
    setEditing({ name, mode });
    setDraft('');
    setError(null);
    setNotice(null);
  }

  return (
    <Shell
      page="users"
      session={whoami}
      transport={transport}
      onSignedOut={onSignedOut}
      title={t('shell.nav_users')}
      intro={<>{t('users.intro')} <LoopbackBadge transport={transport} /></>}
      actions={
        <button type="button" className="secondary" disabled={busy} onClick={() => setCreating((open) => !open)}>
          {creating ? t('users.cancel') : t('users.create_account')}
        </button>
      }
    >
      {notice && <p className="notice" role="status">{notice}</p>}
      {error && <p className="error tint" role="alert">{error}</p>}

      {creating && (
        <section className="group" aria-labelledby="users-create">
          <h2 id="users-create" className="grouptitle">{t('users.new_account')}</h2>
          <div className="card">
            <form className="cardbody" onSubmit={create}>
              <label>
                {t('users.account_name')}
                <input name="account" value={newName} onChange={(e) => setNewName(e.target.value.trim())} autoComplete="off" autoFocus disabled={busy} />
              </label>
              {/* The choice of link, only where both work: a Hub without passkeys issues password links and the hint says why. */}
              {passkeysAvailable && (
                <label>
                  {t('users.invitation_method')}
                  <select value={createMethod} onChange={(e) => setNewMethod(e.target.value as InvitationMethod)} disabled={busy}>
                    <option value="passkey">{t('users.method_passkey')}</option>
                    <option value="password">{t('users.method_password')}</option>
                  </select>
                </label>
              )}
              <label>
                {t('users.password_optional')}
                <input name="password" type="password" value={newPassword} onChange={(e) => setNewPassword(e.target.value)} autoComplete="new-password" disabled={busy} />
              </label>
              <p className="muted">{t(passkeysAvailable ? LINK_WORDS[createMethod].hint : 'users.create_hint_no_passkeys')}</p>
              {createProblem && <p className="error" role="alert">{createProblem}</p>}
              <footer>
                <button type="submit" disabled={busy || !createReady}>{busy ? t('users.creating') : t('users.create_the_account')}</button>
              </footer>
            </form>
          </div>
        </section>
      )}

      {invitation && (
        <section className="group" aria-labelledby="users-invitation">
          <h2 id="users-invitation" className="grouptitle">{t('users.invitation_title', { account: invitation.account })}</h2>
          <div className="card">
            <div className="cardbody">
              <p>{t(linkText(invitation), { account: invitation.account, when: when(invitation.expiresAt, locale) })}</p>
              <p><code>{invitation.url}</code></p>
            </div>
          </div>
        </section>
      )}

      <section className="group" aria-labelledby="users-list">
        <h2 id="users-list" className="grouptitle">{t('users.accounts_title')}</h2>
        {list === null ? (
          !error && <p className="muted">{t('shell.loading')}</p>
        ) : (
          <ul className="card list users">
            {list.accounts.map((account) => {
              const own = account.name === whoami.account;
              const locked = account.lockedUntilMs !== null && account.lockedUntilMs > Date.now();
              const meta = [
                account.admin ? t('users.role_administrator') : t('users.role_member'),
                factorOf(account, t),
                account.hasPassword ? null : t('users.no_password'),
                locked ? t('users.locked_until', { when: when(account.lockedUntilMs!, locale) }) : null,
                account.disabledAtMs !== null ? t('users.state_disabled') : null,
                account.machines.length > 0 ? t(account.machines.length === 1 ? 'users.machines_only_one' : 'users.machines_only_other', { count: account.machines.length }) : null,
              ].filter((part): part is string => part !== null);
              if (editing?.name === account.name && editing.mode === 'password') {
                return (
                  <li key={account.id}>
                    <form className="renameform" onSubmit={(event) => setPassword(event, account.name)}>
                      <label className="sronly" htmlFor={'password-' + account.id}>{t('users.new_password_of', { name: account.name })}</label>
                      <input id={'password-' + account.id} name="new-password" type="password" value={draft} onChange={(e) => setDraft(e.target.value)} placeholder={t('users.new_password_of_hint', { name: account.name, count: MIN_PASSWORD_CHARS })} autoComplete="new-password" autoFocus disabled={busy} />
                      <button type="submit" className="small" disabled={busy || [...draft].length < MIN_PASSWORD_CHARS}>{busy ? t('users.saving') : t('users.set_password')}</button>
                      <button type="button" className="small secondary" onClick={() => setEditing(null)} disabled={busy}>{t('users.cancel')}</button>
                    </form>
                  </li>
                );
              }
              if (editing?.name === account.name && editing.mode === 'delete') {
                return (
                  <li key={account.id}>
                    <span className="rowtitle">{t('users.delete_confirm', { name: account.name })}</span>
                    <span className="rowmeta whole">
                      {account.machines.length > 0 ? t('users.delete_text_machines', { machines: machineNames(account, t) }) : t('users.delete_text')}
                    </span>
                    <span className="rowactions">
                      <button type="button" className="small danger" disabled={busy} onClick={() => void run({ kind: 'delete', name: account.name })}>{busy ? t('users.deleting') : t('users.delete')}</button>
                      <button type="button" className="small secondary" disabled={busy} onClick={() => setEditing(null)}>{t('users.cancel')}</button>
                    </span>
                  </li>
                );
              }
              return (
                <li key={account.id}>
                  <div className="user-copy">
                    <span className="rowtitle">{account.name}{own ? t('users.you_suffix') : ''}</span>
                    <span className="rowmeta">{meta.join(' · ')}</span>
                  </div>
                  {own ? (
                    <HubLink className="button secondary small" href="/security">{t('shell.nav_security')}</HubLink>
                  ) : (
                    <details className="user-manage">
                      <summary aria-label={t('users.manage_account', { name: account.name })}>{t('users.manage')}</summary>
                      <div className="rowactions">
                        <button type="button" className="small secondary" disabled={busy} onClick={() => edit(account.name, 'password')}>{t('users.set_password')}</button>
                        <button type="button" className="small secondary" disabled={busy || (!account.totpEnabled && account.passkeys === 0)} onClick={() => void run({ kind: 'reset', name: account.name })}>{t('users.reset_second_factor')}</button>
                        {/* A link each way where the Hub has passkeys, a password link alone where it has none; never for a disabled account. */}
                        {account.disabledAtMs === null && (passkeysAvailable ? LINKS_WITH_PASSKEYS : LINKS_WITHOUT_PASSKEYS).map((method) => (
                          <button key={method} type="button" className="small secondary" disabled={busy} onClick={() => void run({ kind: 'invite', name: account.name, method })}>{t(LINK_WORDS[method].link)}</button>
                        ))}
                        <button type="button" className="small secondary" disabled={busy} onClick={() => void run({ kind: 'admin', name: account.name, admin: !account.admin })}>{account.admin ? t('users.make_member') : t('users.make_administrator')}</button>
                        <button type="button" className="small secondary" disabled={busy} onClick={() => void run({ kind: 'disabled', name: account.name, disabled: account.disabledAtMs === null })}>{account.disabledAtMs === null ? t('users.disable') : t('users.enable')}</button>
                        <button type="button" className="small secondary quiet" disabled={busy} onClick={() => edit(account.name, 'delete')}>{t('users.delete')}</button>
                      </div>
                    </details>
                  )}
                </li>
              );
            })}
          </ul>
        )}
      </section>

      {pending && <ProveDialog subject={subject(pending, t)} whoami={whoami} singleUse onProved={proved} onClose={() => setPending(null)} />}
    </Shell>
  );
}
