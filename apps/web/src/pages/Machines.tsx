import { HubLink } from '../navigation';
import { useEffect, useRef, useState } from 'react';
import { api, ApiError, messageOf, type MachineDays, type MachineSummary } from '../api';
import { useT } from '../i18n';
import { rememberedProofLive, signInProofLive, type Session } from '../session';
import type { Transport } from '../transport';
import { LoopbackBadge, Shell } from '../Shell';
import { refusalNotice } from '../refusal';
import { ProveDialog } from './ProveDialog';
import { OpenModeDialog } from './OpenModeDialog';
import { getOpenModeChoice, setOpenMode, type OpenMode } from '../open-mode';
import { TunnelMachines } from './TunnelMachines';

/** What the prove dialog is open for on this page: an Open, a renewal (with its lifetime), or a grant's revocation. */
type Asking = { kind: 'open' | 'revoke'; machine: MachineSummary } | { kind: 'renew'; machine: MachineSummary; days: MachineDays };

// The machines page of the gateway line (page-tunnel/0, owner decision of 2026-12-03: the Hub relays the official
// DSH page of a machine): the machines this account may open through the Hub, each with its enter link, as the one
// section of the page, and the way to add one in the head. Opening a machine, renewing its grant and revoking it
// need a fresh proof of the second factor (owner rules of 20:05, 20:45 and 21:10): each asks through ProveDialog
// unless a remembered proof is live, and the Hub's 403 proof_required (a proof that ran out since whoami was read)
// asks the same way; the enter is then followed. The first Open after a sign-in with a second factor asks nothing:
// the sign-in is its proof (owner decision of 2026-12-15). While no second factor is set up the app shows the
// notice instead of this page (App.tsx).
export function MachinesPage({ transport, session, onSignedOut, onChanged }: { transport: Transport; session: Extract<Session, { state: 'signed-in' }>; onSignedOut: () => void; onChanged: () => void }) {
  const t = useT();
  const whoami = session.whoami;
  const [asking, setAsking] = useState<Asking | null>(null);
  const [opening, setOpening] = useState<string | null>(null);
  // The first Open asks where the machine page lands (owner decision of 2026-12-09); a remembered choice
  // becomes the stored preference, and the proof that may follow carries the chosen mode through.
  const [modeAsk, setModeAsk] = useState<MachineSummary | null>(null);
  const pendingMode = useRef<OpenMode | null>(null);
  // An Open this page handed over spent the sign-in's proof, though whoami, read before, still reports it.
  const signInSpent = useRef(false);
  const [version, setVersion] = useState(0);
  const [error, setError] = useState<string | null>(null);
  // A machine's page the Hub refused to load lands here with the reason (Q8 of the 2026-12-04 flow review); the
  // query is dropped from the address bar once read, so a reload does not say it again.
  const [refusal] = useState(() => refusalNotice(window.location.search));
  useEffect(() => {
    if (refusal) window.history.replaceState(null, '', '/machines');
  }, [refusal]);

  // Open navigates this tab to the machine, so the browser may keep this page in its back-forward cache and show
  // it again, as it was left, when the person comes back: "Opening…" on the row and every action disabled, though
  // the navigation is long over (seen on 2026-12-05). A page shown again from that cache clears what it was doing
  // and reads the list and the session again (a remembered proof may have lapsed meanwhile).
  const changed = useRef(onChanged);
  useEffect(() => {
    changed.current = onChanged;
  });
  useEffect(() => {
    function shown(event: PageTransitionEvent) {
      if (!event.persisted) return;
      setOpening(null);
      setAsking(null);
      setModeAsk(null);
      pendingMode.current = null;
      setVersion((count) => count + 1);
      changed.current();
    }
    window.addEventListener('pageshow', shown);
    return () => window.removeEventListener('pageshow', shown);
  }, []);

  // The enter, asked of the Hub first so its refusal lands on this page and not as a JSON answer in the browser:
  // when the ask passes (204), the browser navigates to the enter link, which hands the page over (303). In
  // new-tab mode the tab is born inside the click's gesture (a blank page, so no popup refusal), its opener is
  // severed (the relayed page is untrusted content), and the ask then writes the enter link into it; a refused
  // ask closes the blank tab and the refusal stays on this page. A browser that refuses the tab falls back to
  // this tab, the status quo.
  async function enter(machine: MachineSummary, mode: OpenMode) {
    if (!machine.enter) return;
    setOpening(machine.id);
    let tab: Window | null = null;
    if (mode === 'new-tab') {
      tab = window.open('', '_blank');
      if (tab) tab.opener = null;
    }
    try {
      await api.enter(machine.enter);
      signInSpent.current = true;
      if (tab) {
        tab.location.assign(machine.enter);
        setOpening(null);
      } else {
        window.location.assign(machine.enter);
      }
    } catch (caught) {
      tab?.close();
      if (caught instanceof ApiError && caught.code === 'proof_required') {
        pendingMode.current = mode;
        setAsking({ kind: 'open', machine });
      } else setError(messageOf(caught, t));
      setOpening(null);
    }
  }

  function open(machine: MachineSummary) {
    setError(null);
    const saved = getOpenModeChoice();
    if (saved === null) {
      setModeAsk(machine);
      return;
    }
    proceed(machine, saved);
  }

  // The proof, unless a remembered one is live or the sign-in's own is still unspent; the chosen mode waits for it.
  function proceed(machine: MachineSummary, mode: OpenMode) {
    if (!rememberedProofLive(whoami) && (signInSpent.current || !signInProofLive(whoami))) {
      pendingMode.current = mode;
      setAsking({ kind: 'open', machine });
      return;
    }
    void enter(machine, mode);
  }

  // Revoking a grant follows the Open's rule: asked for through the dialog unless a remembered proof is live,
  // and the Hub's refusal for want of a proof asks the same way. A renewal always goes through the dialog, where
  // the lifetime is chosen before the proof.
  async function revoke(machine: MachineSummary) {
    setOpening(machine.id);
    try {
      await api.grantRevoke(machine.id);
      setVersion((count) => count + 1);
    } catch (caught) {
      if (caught instanceof ApiError && caught.code === 'proof_required') setAsking({ kind: 'revoke', machine });
      else setError(messageOf(caught, t));
    }
    setOpening(null);
  }

  function revokeAsk(machine: MachineSummary) {
    setError(null);
    if (!rememberedProofLive(whoami)) {
      setAsking({ kind: 'revoke', machine });
      return;
    }
    void revoke(machine);
  }

  // After the proof: whoami again (a remembered proof shows as Ready), then what the proof was for.
  async function proved() {
    const ask = asking;
    setAsking(null);
    onChanged();
    if (!ask) return;
    if (ask.kind === 'open') {
      const mode = pendingMode.current ?? getOpenModeChoice() ?? 'same-tab';
      pendingMode.current = null;
      await enter(ask.machine, mode);
      return;
    }
    if (ask.kind === 'renew') {
      setOpening(ask.machine.id);
      try {
        await api.machineRenew(ask.machine.id, ask.days);
        setVersion((count) => count + 1);
      } catch (caught) {
        setError(messageOf(caught, t));
      }
      setOpening(null);
      return;
    }
    await revoke(ask.machine);
  }

  return (
    <Shell
      page="machines"
      session={whoami}
      transport={transport}
      onSignedOut={onSignedOut}
      title={t('machines.title')}
      intro={<>{t('machines.intro', { account: whoami.account })} <LoopbackBadge transport={transport} /></>}
      actions={<HubLink className="button" href="/add"><span aria-hidden="true">+</span> {t('add.title')}</HubLink>}
    >
      {refusal && !error && <p className="error tint" role="alert" data-testid="machine-refusal">{t(refusal.key, refusal.params)}</p>}
      {error && <p className="error tint" role="alert">{error}</p>}
      <TunnelMachines remembered={rememberedProofLive(whoami)} opening={opening} version={version} onOpen={open} onRenew={(machine) => setAsking({ kind: 'renew', machine, days: 90 })} onRevoke={revokeAsk} />
      {modeAsk && (
        <OpenModeDialog
          machine={modeAsk}
          onChoose={(mode, remember) => {
            if (remember) setOpenMode(mode);
            const machine = modeAsk;
            setModeAsk(null);
            proceed(machine, mode);
          }}
          onClose={() => setModeAsk(null)}
        />
      )}
      {asking?.kind === 'open' && <ProveDialog subject={t('machines.subject_open', { name: asking.machine.name })} whoami={whoami} onProved={() => void proved()} onClose={() => setAsking(null)} />}
      {asking?.kind === 'revoke' && <ProveDialog subject={t('machines.subject_revoke', { name: asking.machine.name })} whoami={whoami} onProved={() => void proved()} onClose={() => setAsking(null)} />}
      {asking?.kind === 'renew' && (
        <ProveDialog
          subject={t('machines.subject_renew', { name: asking.machine.name })}
          whoami={whoami}
          lifetime={{ value: asking.days, onChange: (days) => setAsking({ ...asking, days }) }}
          onProved={() => void proved()}
          onClose={() => setAsking(null)}
        />
      )}
    </Shell>
  );
}
