import { useEffect, useState, type FormEvent } from 'react';
import { api, ApiError, messageOf, type AccountView, type AdminAccounts } from '../api';
import type { Session } from '../session';
import type { Transport } from '../transport';
import { LoopbackBadge, Shell } from '../Shell';
import { ProveDialog } from './ProveDialog';

function when(ms: number): string {
  return new Date(ms).toLocaleString(undefined, { month: 'short', day: 'numeric', hour: 'numeric', minute: '2-digit' });
}

/** The Hub's minimum, checked here too so a short password does not cost a proof. */
const MIN_PASSWORD_CHARS = 12;
/** The Hub's account names: 1-64 letters, digits, '.', '_' or '-', starting with a letter or digit. */
const ACCOUNT_NAME = /^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$/;

/** What the administrator asked for; kept while the proof dialog is open, then sent again once. */
type Action =
  | { kind: 'create'; account: string; password: string }
  | { kind: 'password'; name: string; password: string }
  | { kind: 'reset'; name: string }
  | { kind: 'invite'; name: string }
  | { kind: 'admin'; name: string; admin: boolean }
  | { kind: 'disabled'; name: string; disabled: boolean }
  | { kind: 'delete'; name: string };

function subject(action: Action): string {
  switch (action.kind) {
    case 'create':
      return `Creating the account ${action.account}`;
    case 'password':
      return `Setting the password of ${action.name}`;
    case 'reset':
      return `Resetting the second factor of ${action.name}`;
    case 'invite':
      return `Creating an invitation link for ${action.name}`;
    case 'admin':
      return action.admin ? `Making ${action.name} an administrator` : `Making ${action.name} a member`;
    case 'disabled':
      return action.disabled ? `Disabling the account ${action.name}` : `Enabling the account ${action.name}`;
    case 'delete':
      return `Deleting the account ${action.name}`;
  }
}

/** The second factor of an account in words. */
function factorOf(account: AccountView): string {
  const passkeys = account.passkeys > 0 ? `${account.passkeys} passkey${account.passkeys === 1 ? '' : 's'}` : null;
  if (account.totpEnabled && passkeys) return 'authenticator app · ' + passkeys;
  if (account.totpEnabled) return 'authenticator app';
  return passkeys ?? 'no second factor yet';
}

/** The machines only an account reaches, by the name they joined with. */
function machineNames(account: AccountView): string {
  return account.machines.map((machine) => machine.label || machine.machineId).join(', ');
}

/**
 * The Users page (2026-12-05, administrators only; the first account of a Hub is one): every account, and what an
 * administrator does to another one - create it (with a password, and a passkey invitation where the Hub has
 * passkeys), overwrite its password, reset its second factor for a person who lost theirs, issue a new invitation
 * (not to a disabled account), make it an administrator or a member, disable or enable it, and delete it with the
 * machines only it reaches. The administrator's own
 * account is changed on Sign-in security, and the Hub keeps at least one administrator.
 *
 * Each change is sent first without a proof: the Hub checks the request (a name in use, the own account, the last
 * administrator) before it asks for one, so a refused change costs no proof. A 403 proof_required opens ProveDialog
 * for a single-use proof (a remembered one does not cover account management), and the change is sent once more.
 */
export function UsersPage({ transport, session, onSignedOut, onChanged }: { transport: Transport; session: Extract<Session, { state: 'signed-in' }>; onSignedOut: () => void; onChanged: () => void }) {
  const whoami = session.whoami;
  const [list, setList] = useState<AdminAccounts | null>(null);
  const [creating, setCreating] = useState(false);
  const [newName, setNewName] = useState('');
  const [newPassword, setNewPassword] = useState('');
  const [editing, setEditing] = useState<{ name: string; mode: 'password' | 'delete' } | null>(null);
  const [draft, setDraft] = useState('');
  const [invitation, setInvitation] = useState<{ account: string; url: string; expiresAt: number } | null>(null);
  const [pending, setPending] = useState<Action | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  async function load() {
    try {
      setList(await api.adminAccounts());
    } catch (caught) {
      setError(messageOf(caught));
    }
  }

  useEffect(() => {
    void load();
  }, []);

  const passkeysAvailable = list?.passkeysAvailable ?? whoami.passkeysAvailable;

  async function send(action: Action): Promise<string> {
    switch (action.kind) {
      case 'create': {
        const made = await api.adminCreate(action.account, action.password || undefined);
        setCreating(false);
        setNewName('');
        setNewPassword('');
        if (passkeysAvailable) {
          setInvitation({ account: made.account.name, url: made.invitation.url, expiresAt: made.invitation.expiresAt });
          return `The account ${made.account.name} is created. Pass it the invitation link below to register a passkey${made.account.hasPassword ? ', or the password you set' : ''}.`;
        }
        return `The account ${made.account.name} is created: it signs in with the password you set, then sets up an authenticator app.`;
      }
      case 'password':
        await api.adminPassword(action.name, action.password);
        setEditing(null);
        setDraft('');
        return `The password of ${action.name} is set; its sign-ins ended.`;
      case 'reset':
        await api.adminResetSecondFactor(action.name);
        return `The second factor of ${action.name} is reset: its authenticator app is off, its passkeys are deleted and its sign-ins ended. It sets up a new one at its next sign-in.`;
      case 'invite': {
        const issued = await api.adminInvitation(action.name);
        setInvitation(issued);
        return `An invitation link for ${action.name} is below.`;
      }
      case 'admin':
        await api.adminSetAdmin(action.name, action.admin);
        return action.admin ? `${action.name} is an administrator.` : `${action.name} is a member.`;
      case 'disabled':
        await api.adminSetDisabled(action.name, action.disabled);
        return action.disabled
          ? `${action.name} is disabled: its sign-ins and open invitation links ended, and it cannot sign in until it is enabled again.`
          : `${action.name} is enabled: it can sign in again.`;
      case 'delete': {
        const gone = await api.adminDelete(action.name);
        setEditing(null);
        const machines = gone.machinesRemoved.length;
        return `The account ${gone.deleted} is deleted` + (machines > 0 ? ` with ${machines} machine${machines === 1 ? '' : 's'} only it reached.` : '.');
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
      else setError(messageOf(caught));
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
      ? 'A name is 1-64 letters, digits, ".", "_" or "-", starting with a letter or digit.'
      : newPassword.length > 0 && [...newPassword].length < MIN_PASSWORD_CHARS
        ? `A password has at least ${MIN_PASSWORD_CHARS} characters.`
        : null;
  // Without passkeys a new account can sign in with a password only, so one is required.
  const createReady = ACCOUNT_NAME.test(newName) && createProblem === null && (passkeysAvailable || newPassword.length > 0);

  function create(event: FormEvent) {
    event.preventDefault();
    if (createReady && !busy) void run({ kind: 'create', account: newName, password: newPassword });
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
      title="Users"
      intro={<>The accounts of this Hub. Change your own on Sign-in security. <LoopbackBadge transport={transport} /></>}
      actions={
        <button type="button" className="secondary" disabled={busy} onClick={() => setCreating((open) => !open)}>
          {creating ? 'Cancel' : 'Create an account'}
        </button>
      }
    >
      {notice && <p className="notice" role="status">{notice}</p>}
      {error && <p className="error tint" role="alert">{error}</p>}

      {creating && (
        <section className="group" aria-labelledby="users-create">
          <h2 id="users-create" className="grouptitle">New account</h2>
          <div className="card">
            <form className="cardbody" onSubmit={create}>
              <label>
                Account name
                <input name="account" value={newName} onChange={(e) => setNewName(e.target.value.trim())} autoComplete="off" autoFocus disabled={busy} />
              </label>
              <label>
                {passkeysAvailable ? 'Password (optional)' : 'Password'}
                <input name="password" type="password" value={newPassword} onChange={(e) => setNewPassword(e.target.value)} autoComplete="new-password" disabled={busy} />
              </label>
              <p className="muted">
                {passkeysAvailable
                  ? 'The account gets a passkey invitation link (one use, 15 minutes). A password lets it sign in without one; at least 12 characters.'
                  : 'This Hub has no passkeys (it is reached at an IP address), so the account signs in with this password and then sets up an authenticator app. At least 12 characters.'}
              </p>
              {createProblem && <p className="error" role="alert">{createProblem}</p>}
              <footer>
                <button type="submit" disabled={busy || !createReady}>{busy ? 'Creating…' : 'Create the account'}</button>
              </footer>
            </form>
          </div>
        </section>
      )}

      {invitation && (
        <section className="group" aria-labelledby="users-invitation">
          <h2 id="users-invitation" className="grouptitle">Invitation link for {invitation.account}</h2>
          <div className="card">
            <div className="cardbody">
              <p>Shown here only once: pass it by hand. It registers a passkey for {invitation.account} and expires {when(invitation.expiresAt)}.</p>
              <p><code>{invitation.url}</code></p>
            </div>
          </div>
        </section>
      )}

      <section className="group" aria-labelledby="users-list">
        <h2 id="users-list" className="grouptitle">Accounts</h2>
        {list === null ? (
          !error && <p className="muted">Loading…</p>
        ) : (
          <ul className="card list users">
            {list.accounts.map((account) => {
              const own = account.name === whoami.account;
              const locked = account.lockedUntilMs !== null && account.lockedUntilMs > Date.now();
              const meta = [
                account.admin ? 'administrator' : 'member',
                factorOf(account),
                account.hasPassword ? null : 'no password',
                locked ? `locked until ${when(account.lockedUntilMs!)}` : null,
                account.disabledAtMs !== null ? 'disabled' : null,
                account.machines.length > 0 ? `${account.machines.length} machine${account.machines.length === 1 ? '' : 's'} only it reaches` : null,
              ].filter((part): part is string => part !== null);
              if (editing?.name === account.name && editing.mode === 'password') {
                return (
                  <li key={account.id}>
                    <form className="renameform" onSubmit={(event) => setPassword(event, account.name)}>
                      <label className="sronly" htmlFor={'password-' + account.id}>New password of {account.name}</label>
                      <input id={'password-' + account.id} name="new-password" type="password" value={draft} onChange={(e) => setDraft(e.target.value)} placeholder={`New password of ${account.name} (at least ${MIN_PASSWORD_CHARS} characters)`} autoComplete="new-password" autoFocus disabled={busy} />
                      <button type="submit" className="small" disabled={busy || [...draft].length < MIN_PASSWORD_CHARS}>{busy ? 'Saving…' : 'Set password'}</button>
                      <button type="button" className="small secondary" onClick={() => setEditing(null)} disabled={busy}>Cancel</button>
                    </form>
                  </li>
                );
              }
              if (editing?.name === account.name && editing.mode === 'delete') {
                return (
                  <li key={account.id}>
                    <span className="rowtitle">Delete {account.name}?</span>
                    <span className="rowmeta whole">
                      Its sign-ins end{account.machines.length > 0 ? `; these machines go with it: ${machineNames(account)}` : ''}. Machines other accounts can open stay.
                    </span>
                    <span className="rowactions">
                      <button type="button" className="small danger" disabled={busy} onClick={() => void run({ kind: 'delete', name: account.name })}>{busy ? 'Deleting…' : 'Delete'}</button>
                      <button type="button" className="small secondary" disabled={busy} onClick={() => setEditing(null)}>Cancel</button>
                    </span>
                  </li>
                );
              }
              return (
                <li key={account.id}>
                  <span className="rowtitle">{account.name}{own ? ' (you)' : ''}</span>
                  <span className="rowmeta">{meta.join(' · ')}</span>
                  <span className="rowactions">
                    {own ? (
                      <a className="button secondary small" href="/security">Sign-in security</a>
                    ) : (
                      <>
                        <button type="button" className="small secondary" disabled={busy} onClick={() => edit(account.name, 'password')}>Set password</button>
                        <button type="button" className="small secondary" disabled={busy || (!account.totpEnabled && account.passkeys === 0)} onClick={() => void run({ kind: 'reset', name: account.name })}>Reset second factor</button>
                        {passkeysAvailable && account.disabledAtMs === null && <button type="button" className="small secondary" disabled={busy} onClick={() => void run({ kind: 'invite', name: account.name })}>Invitation link</button>}
                        <button type="button" className="small secondary" disabled={busy} onClick={() => void run({ kind: 'admin', name: account.name, admin: !account.admin })}>{account.admin ? 'Make member' : 'Make administrator'}</button>
                        <button type="button" className="small secondary" disabled={busy} onClick={() => void run({ kind: 'disabled', name: account.name, disabled: account.disabledAtMs === null })}>{account.disabledAtMs === null ? 'Disable' : 'Enable'}</button>
                        <button type="button" className="small secondary quiet" disabled={busy} onClick={() => edit(account.name, 'delete')}>Delete</button>
                      </>
                    )}
                  </span>
                </li>
              );
            })}
          </ul>
        )}
      </section>

      {pending && <ProveDialog subject={subject(pending)} whoami={whoami} singleUse onProved={proved} onClose={() => setPending(null)} />}
    </Shell>
  );
}
