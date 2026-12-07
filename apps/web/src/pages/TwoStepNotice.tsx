import { HubLink } from '../navigation';
import type { ReactNode } from 'react';
import { useT } from '../i18n';
import { Shell, type Page } from '../Shell';
import type { Session } from '../session';
import type { Transport } from '../transport';

// The notice every page but Sign-in security shows while the account has no second factor (owner rule of
// 2026-12-03 20:35: a second factor is required, and either a passkey or the authenticator app satisfies it).
// The Hub refuses the data of those pages, so the page is replaced by the one step that unlocks it, in the
// shell: the sidebar stays, so the pages remain discoverable, with their rows disabled (Shell .locked).
export function TwoStepNotice({ page, title, intro, session, transport, onSignedOut }: { page: Page; title: string; intro?: ReactNode; session: Extract<Session, { state: 'signed-in' }>; transport: Transport; onSignedOut: () => void }) {
  const t = useT();
  return (
    <Shell page={page} session={session.whoami} transport={transport} onSignedOut={onSignedOut} title={title} intro={intro} locked>
      <section className="group" aria-labelledby="two-step-notice">
        <div className="card rowline">
          <div className="rowtext">
            {/* The title is the locked sidebar row's hint (shell.locked_hint): the one sentence that says what unlocks. */}
            <h2 id="two-step-notice">{t('shell.locked_hint')}</h2>
            <p>{t('signin.notice_text')}</p>
            {session.whoami.passkeysAvailable && <p className="muted">{t('signin.notice_invitation')}</p>}
          </div>
          <HubLink className="button" href="/security">{t('signin.notice_action')}</HubLink>
        </div>
      </section>
    </Shell>
  );
}
