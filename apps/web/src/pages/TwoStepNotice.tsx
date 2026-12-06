import type { ReactNode } from 'react';
import { Shell, type Page } from '../Shell';
import type { Session } from '../session';
import type { Transport } from '../transport';

// The notice every page but Sign-in security shows while the account has no second factor (owner rule of
// 2026-12-03 20:35: a second factor is required, and either a passkey or the authenticator app satisfies it).
// The Hub refuses the data of those pages, so the page is replaced by the one step that unlocks it, in the
// shell: the sidebar stays, so the pages remain discoverable, with their rows disabled (Shell .locked).
export function TwoStepNotice({ page, title, intro, session, transport, onSignedOut }: { page: Page; title: string; intro?: ReactNode; session: Extract<Session, { state: 'signed-in' }>; transport: Transport; onSignedOut: () => void }) {
  return (
    <Shell page={page} session={session.whoami} transport={transport} onSignedOut={onSignedOut} title={title} intro={intro} locked>
      <section className="group" aria-labelledby="two-step-notice">
        <div className="card rowline">
          <div className="rowtext">
            <h2 id="two-step-notice">Set up a second factor first</h2>
            <p>The Hub keeps machines and account management locked until this account has an authenticator app or a passkey.</p>
            {session.whoami.passkeysAvailable && <p className="muted">Have an invitation link from your administrator? Register a passkey with it.</p>}
          </div>
          <a className="button" href="/security">Set up a second factor</a>
        </div>
      </section>
    </Shell>
  );
}
