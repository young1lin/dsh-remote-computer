import { useEffect, useRef, useState, type ReactNode } from 'react'
import { Button, IconRightUpOutlineRegular, Input, Modal, StateDot, Tag, Toast, type TagTone } from '@deepseek-ai/dsh-client-ui-primitives'
import { JOIN_PATH, LEAVE_PATH, NAME_PATH, tunnelOf, waitingForConfirmation, type StatusDocument } from '../shared/status'
import { fetchStatus, HubConfirmation, postAction } from './api'
import type { LiveConfigForm } from './dsh-types'
import { Failure, PanelFolderPicker } from './row-settings-page'
import { hubPageOf, matchCodeText, stateView, type StateTone } from './state-words'
import { knownStatus, pollDelay, rememberStatus } from './status-cache'
import { acquireStyle } from './styles'

/** The panel key: the `main` entry's key and the sidebar row's id are the same string. */
export const PANEL_ID = 'dsh-remote-computer'

/** The states in which leaving makes sense: a Hub is pinned, or a join is under way or refused. */
const LEAVABLE: ReadonlySet<string> = new Set(['joined', 'connecting', 'offline', 'bad-ticket', 'hub-changed'])

type Notice = { tone: 'ok' | 'err'; text: string }

const DOT_OF: Record<StateTone, 'idle' | 'ongoing' | 'done' | 'error' | 'warning'> = { idle: 'idle', ongoing: 'ongoing', done: 'done', error: 'error', warning: 'warning' }
const TAG_OF: Record<StateTone, TagTone> = { idle: 'neutral', ongoing: 'info', done: 'success', error: 'danger', warning: 'warning' }

/**
 * The Remote Computer page, laid out like DSH's Plugins page: the title with the state's tag and
 * the way to the Hub; the state in plain words with the machine's facts; the join field (the
 * pasted add-machine link, then a dialog naming the Hub it gives control to); the accounts the
 * Hub removed; this machine's settings rows (its name in the Hub, Leave with a dialog); and the
 * folder picker switch. The status is polled from the Host half; every action is answered with
 * the new status, a success shows as DSH's toast and a failure stays on the page. An opening
 * paints the status the page read last (status-cache.ts) and reads it again at once; the
 * sections that depend on the state wait for a status, so the join field never shows for a
 * moment on a joined machine.
 */
export function GatePage({ settingsForm }: { settingsForm?: () => LiveConfigForm | undefined } = {}): ReactNode {
  const [status, setStatus] = useState<StatusDocument | undefined>(knownStatus)
  const [readError, setReadError] = useState<string | undefined>()
  const [refresh, setRefresh] = useState(0)
  const [busy, setBusy] = useState(false)
  const [notice, setNotice] = useState<Notice | undefined>()
  const [link, setLink] = useState('')
  const [draft, setDraft] = useState<string | undefined>()
  const [confirmLeave, setConfirmLeave] = useState(false)
  /** The Hub origin the join route asked the person to confirm, while its dialog is open. */
  const [confirmHub, setConfirmHub] = useState<string | undefined>()

  useEffect(() => acquireStyle(), [])
  const joined = status?.state === 'joined'
  /** What the page shows now, for the poll's cadence: a change of state does not restart the poll. */
  const shown = useRef(status)
  useEffect(() => {
    shown.current = status
    if (status !== undefined) rememberStatus(status)
  }, [status])
  useEffect(() => {
    let alive = true
    let timer: ReturnType<typeof setTimeout> | undefined
    const tick = async (): Promise<void> => {
      let read = shown.current
      try {
        read = await fetchStatus()
        if (!alive) return
        setStatus(read)
        setReadError(undefined)
      } catch (error) {
        if (alive) setReadError(String((error as Error)?.message ?? error))
      } finally {
        if (alive) timer = setTimeout(() => void tick(), pollDelay(read))
      }
    }
    void tick()
    return () => {
      alive = false
      if (timer !== undefined) clearTimeout(timer)
    }
  }, [refresh])

  /** After a switch change: read the status now, and again once the picker swap had time to finish. */
  const reread = (): void => {
    setRefresh(count => count + 1)
    setTimeout(() => setRefresh(count => count + 1), 1500)
  }

  const run = async (action: () => Promise<StatusDocument | undefined>, done?: string): Promise<void> => {
    setBusy(true)
    setNotice(undefined)
    try {
      const doc = await action()
      if (doc === undefined) return
      setStatus(doc)
      if (done) setNotice({ tone: 'ok', text: done })
    } catch (error) {
      setNotice({ tone: 'err', text: String((error as Error)?.message ?? error) })
    } finally {
      setBusy(false)
      setRefresh((n) => n + 1)
    }
  }

  /** Join: the first call names the Hub (HubConfirmation opens the dialog); the confirmed call carries its origin back. */
  const join = (hubOrigin?: string): Promise<void> =>
    run(async () => {
      try {
        return await postAction(JOIN_PATH, hubOrigin === undefined ? { link } : { link, hubOrigin })
      } catch (error) {
        if (!(error instanceof HubConfirmation)) throw error
        setConfirmHub(error.hubOrigin)
        return undefined
      }
    })

  const view = status === undefined ? undefined : stateView(status)
  const tone = view?.tone ?? 'idle'
  const nameLocked = status !== undefined && status.machineName !== ''
  const currentName = status?.name ?? ''
  const draftName = draft ?? currentName
  const canSaveName = !busy && !nameLocked && draftName.trim() !== '' && draftName.trim() !== currentName
  const saveName = (): void => {
    const name = draftName.trim()
    void run(() => postAction(NAME_PATH, { name }), 'Saved. The Hub now shows this machine as ' + name + '.')
    setDraft(undefined)
  }
  const canLeave = status !== undefined && (status.pinnedHubWs !== undefined || LEAVABLE.has(status.state))
  const hubPage = status?.hubUrl ? hubPageOf(status.hubUrl) : undefined
  /** The Hub address as configured, shown apart from the pinned tunnel only when the two differ. */
  const hubAddress = status?.hubUrl && tunnelOf(status.hubUrl) !== status.pinnedHubWs ? status.hubUrl : undefined
  // The Hub's machines page has its own fact and the head's button; the state's lines say the rest.
  const lines = view === undefined ? [] : view.lines.filter((line) => line !== '' && !(view.hubPage !== undefined && line.endsWith(view.hubPage)))
  const ok = notice?.tone === 'ok' ? notice : undefined

  return (
    <div className="drc-root" data-testid="drc-gate-page" data-state={status?.state ?? 'unknown'}>
      <div className="drc-page">
        <header className="drc-head">
          <div className="drc-heading">
            <div className="drc-title-row">
              <h1 className="drc-title">Remote Computer</h1>
              <Tag tone={view ? TAG_OF[tone] : 'quiet'}>
                <span data-testid="drc-state-tag">{view ? view.badge : 'Reading...'}</span>
              </Tag>
            </div>
            <p className="drc-intro">Open this DSH from your other devices through your own Hub.</p>
          </div>
          {hubPage ? (
            <div className="drc-toolbar">
              <Button variant="outline" size="sm" data-testid="drc-open-hub" icon={<IconRightUpOutlineRegular size={13} />} onClick={() => window.open(hubPage, '_blank', 'noopener,noreferrer')}>
                Open the Hub
              </Button>
            </div>
          ) : null}
        </header>

        {readError ? <Failure testId="drc-read-error">The Host did not answer its status: {readError}</Failure> : null}
        {notice?.tone === 'err' ? <Failure testId="drc-notice">{notice.text}</Failure> : null}
        {ok ? <Toast text={ok.text} tone="success" onDone={() => setNotice((current) => (current === ok ? undefined : current))} /> : null}

        <section className="drc-section" data-testid="drc-status-card" aria-live="polite">
          {view === undefined ? (
            <p className="drc-loading">Reading the Host status...</p>
          ) : (
            <>
              <div className="drc-state" data-testid="drc-state">
                <StateDot state={DOT_OF[tone]} />
                {view.title}
              </div>
              {lines.length > 0 || status?.detail ? (
                <div className="drc-lines">
                  {lines.map((line) => (
                    <p className="drc-line" key={line}>
                      {line}
                    </p>
                  ))}
                  {status?.detail ? (
                    <p className="drc-detail" data-testid="drc-detail">
                      {status.detail}
                    </p>
                  ) : null}
                </div>
              ) : null}
              {status?.matchCode && waitingForConfirmation(status) ? (
                <div className="drc-match" data-testid="drc-match">
                  <small>Matching code</small>
                  <b className="drc-code">{matchCodeText(status.matchCode)}</b>
                  <span>Compare it with the code on your Hub&apos;s add-machine page, then confirm there.</span>
                </div>
              ) : null}
              {hubPage || status?.pinnedHubWs || hubAddress || status?.machineId ? (
                <dl className="drc-facts" data-testid="drc-facts">
                  {hubPage ? (
                    <div>
                      <dt>Hub</dt>
                      <dd>
                        <a href={hubPage} target="_blank" rel="noreferrer" data-testid="drc-hub-page">
                          {hubPage}
                        </a>
                      </dd>
                    </div>
                  ) : null}
                  {status?.pinnedHubWs ? (
                    <div>
                      <dt>Joined to</dt>
                      <dd>
                        <code>{status.pinnedHubWs}</code>
                      </dd>
                    </div>
                  ) : null}
                  {hubAddress ? (
                    <div>
                      <dt>Hub address</dt>
                      <dd>
                        <code>{hubAddress}</code>
                      </dd>
                    </div>
                  ) : null}
                  {status?.machineId ? (
                    <div>
                      <dt>Machine ID</dt>
                      <dd>
                        <code>{status.machineId}</code>
                      </dd>
                    </div>
                  ) : null}
                </dl>
              ) : null}
            </>
          )}
        </section>

        {status !== undefined && status.state !== 'no-web-server' && !joined ? (
          <form
            className="drc-section"
            data-testid="drc-join-form"
            onSubmit={(event) => {
              event.preventDefault()
              setConfirmHub(undefined)
              void join()
            }}
          >
            <h2 className="drc-section-title">
              <label htmlFor="drc-join-link">Join a Hub</label>
            </h2>
            <p className="drc-section-desc">On your Hub, add a machine and copy the link it gives you. The link works once.</p>
            <div className="drc-join">
              <Input
                id="drc-join-link"
                className="drc-link-input"
                data-testid="drc-join-input"
                placeholder="Paste the add-machine link"
                autoComplete="off"
                spellCheck={false}
                value={link}
                disabled={busy}
                onChange={(event) => {
                  setLink(event.target.value)
                  setConfirmHub(undefined)
                }}
              />
              <Button type="submit" variant="primary" size="sm" data-testid="drc-join-button" disabled={busy || !link.trim() || confirmHub !== undefined}>
                Join
              </Button>
            </div>
          </form>
        ) : null}

        {status?.revokedAccess && status.revokedAccess.length > 0 ? (
          <section className="drc-section" data-testid="drc-revoked-access">
            <h2 className="drc-section-title">Access removed by the Hub</h2>
            <div className="drc-rows">
              {status.revokedAccess.map((entry) => (
                <div className="drc-row" key={entry.account + '@' + entry.at}>
                  <div className="drc-row-text">
                    <span className="drc-row-title">{entry.name}</span>
                    <p className="drc-row-desc">
                      Account {entry.account} can no longer open this machine since {new Date(entry.at).toLocaleString()}.
                    </p>
                  </div>
                </div>
              ))}
            </div>
          </section>
        ) : null}

        {status !== undefined && status.state !== 'no-web-server' ? (
          <section className="drc-section" data-testid="drc-name-card">
            <h2 className="drc-section-title">This machine</h2>
            <div className="drc-rows">
              <div className="drc-row">
                <div className="drc-row-text">
                  <label className="drc-row-title" htmlFor="drc-name">
                    Name in the Hub
                  </label>
                  <p className="drc-row-desc">
                    {nameLocked
                      ? "Set in the plugin row's configuration in this profile's cordis.patch.yml. Clear it there to rename here."
                      : 'How the Hub lists this machine.'}
                  </p>
                </div>
                <form
                  className="drc-row-end"
                  onSubmit={(event) => {
                    event.preventDefault()
                    if (canSaveName) saveName()
                  }}
                >
                  <Input id="drc-name" className="drc-name-input" data-testid="drc-name-input" value={draftName} maxLength={60} autoComplete="off" disabled={busy || nameLocked} onChange={(event) => setDraft(event.target.value)} />
                  <Button type="submit" variant="outline" size="sm" data-testid="drc-name-save" disabled={!canSaveName}>
                    Save
                  </Button>
                </form>
              </div>
              {canLeave ? (
                <div className="drc-row">
                  <div className="drc-row-text">
                    <span className="drc-row-title">Leave this Hub</span>
                    <p className="drc-row-desc">This machine goes offline there and its device key is deleted here. Joining again needs a new add-machine link.</p>
                  </div>
                  <div className="drc-row-end">
                    <Button variant="outline" size="sm" className="drc-danger" data-testid="drc-leave" disabled={busy} onClick={() => setConfirmLeave(true)}>
                      Leave
                    </Button>
                  </div>
                </div>
              ) : null}
            </div>
          </section>
        ) : null}

        {status !== undefined ? <PanelFolderPicker live={settingsForm?.()} picker={status.folderPicker} onChanged={reread} /> : null}
      </div>

      <Modal
        open={confirmHub !== undefined}
        onClose={() => setConfirmHub(undefined)}
        title="Give this Hub full control of this DSH?"
        closeLabel="Close"
        tone="warning"
        className="drc-dialog"
        footer={
          <>
            <Button variant="outline" data-testid="drc-hub-cancel" disabled={busy} onClick={() => setConfirmHub(undefined)}>
              Cancel
            </Button>
            <Button
              variant="primary"
              data-testid="drc-hub-confirm-button"
              disabled={busy}
              onClick={() => {
                const origin = confirmHub
                setConfirmHub(undefined)
                void join(origin)
              }}
            >
              Join this Hub
            </Button>
          </>
        }
      >
        <p className="drc-dialog-text" data-testid="drc-hub-confirm">
          The Hub at <code data-testid="drc-hub-origin">{confirmHub}</code> gets full control of this DSH. Every account it lets open this machine can use DSH here as you: run agents and tools, read and change files. Join only a Hub you run or trust.
        </p>
      </Modal>

      <Modal
        open={confirmLeave}
        onClose={() => setConfirmLeave(false)}
        title="Leave this Hub?"
        closeLabel="Close"
        tone="warning"
        className="drc-dialog"
        footer={
          <>
            <Button variant="outline" data-testid="drc-leave-cancel" disabled={busy} onClick={() => setConfirmLeave(false)}>
              Cancel
            </Button>
            <Button
              variant="primary"
              data-testid="drc-leave-confirm-button"
              disabled={busy}
              onClick={() => {
                setConfirmLeave(false)
                void run(() => postAction(LEAVE_PATH, {}), 'Left the Hub.')
              }}
            >
              Leave
            </Button>
          </>
        }
      >
        <p className="drc-dialog-text" data-testid="drc-leave-confirm">
          This machine goes offline on the Hub, its device key is deleted, and joining again needs a new add-machine link.
        </p>
      </Modal>
    </div>
  )
}
