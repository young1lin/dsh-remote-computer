/**
 * The switch between the in-page folder browser and DSH's own picker, in two places: the plugin
 * row's Configure page on DSH's Plugins page (`plugins.row.config`, written through the form DSH
 * hands the entry) and a card on the Remote Computer panel (the same form, from DSH's
 * configForms service). Both show what serves a folder pick now, from the Host half's status,
 * and speak the language DSH is in (locale.ts): main.tsx hands both the same words.
 */
import { useCallback, useEffect, useState, useSyncExternalStore, type ReactNode } from 'react'
import { IconWarningOutlineRegular, Switch } from '@deepseek-ai/dsh-client-ui-primitives'
import { fetchStatus } from './api'
import { canWrite, folderPickerOn, folderPickerOps, folderPickerStateOf, folderPickerWords, readRowForm, switchLockedWords } from './row-settings'
import { englishWords, type Translate, type Words } from './locale'
import { knownStatus, rememberStatus } from './status-cache'
import { acquireStyle } from './styles'
import type { ConfigPageForm, LiveConfigForm } from './dsh-types'
import type { FolderPickerState } from '../shared/status'
import { useWords } from './use-words'

/** How often the page re-reads the status while it is open. */
const STATUS_POLL_MS = 2000

/** A failure line, as DSH's Plugins page draws one: the warning glyph and the reason in the error color. */
export function Failure({ children, testId }: { children: ReactNode; testId?: string }): ReactNode {
  return (
    <p className="drc-failure" role="alert" data-testid={testId}>
      <IconWarningOutlineRegular size={16} />
      <span>{children}</span>
    </p>
  )
}

/** The row's entry on DSH's Plugins page: the one-line summary, or the Configure page. DSH calls it with its own props; `words` is what main.tsx adds. */
export function RowSettings(props: Record<string, unknown>): ReactNode {
  const words = (props['words'] as Words | undefined) ?? englishWords
  const t = useWords(words)
  if (props['view'] === 'summary') return t('picker.summary')
  return <RowSettingsPage form={readRowForm(props['form'])} words={words} />
}

function RowSettingsPage({ form, words }: { form: ConfigPageForm | undefined; words: Words }): ReactNode {
  const t = useWords(words)
  const [picker, setPicker] = useState<FolderPickerState | undefined>(() => {
    const known = knownStatus()
    return known === undefined ? undefined : folderPickerStateOf(known)
  })

  useEffect(() => acquireStyle(), [])
  useEffect(() => {
    let alive = true
    let timer: ReturnType<typeof setTimeout> | undefined
    const tick = async (): Promise<void> => {
      try {
        const doc = await fetchStatus()
        if (!alive) return
        rememberStatus(doc)
        setPicker(folderPickerStateOf(doc))
      } catch {
        if (alive) setPicker(undefined)
      } finally {
        if (alive) timer = setTimeout(() => void tick(), STATUS_POLL_MS)
      }
    }
    void tick()
    return () => {
      alive = false
      if (timer !== undefined) clearTimeout(timer)
    }
  }, [])

  return (
    <div className="drc-root drc-embedded">
      <FolderPickerCard form={form} picker={picker} t={t} />
      <p className="drc-hint">{t('picker.hint')}</p>
    </div>
  )
}

const NO_SUBSCRIPTION = (): (() => void) => () => {}

/**
 * The panel's card: the row's live form from DSH's configForms service, followed while the
 * panel is open, so a change made on the Plugins page shows here too.
 */
export function PanelFolderPicker({ live, picker, onChanged, words }: { live: LiveConfigForm | undefined; picker: FolderPickerState | undefined; onChanged?: () => void; words: Words }): ReactNode {
  const t = useWords(words)
  const subscribe = useCallback((listener: () => void) => (live ? live.subscribe(listener) : NO_SUBSCRIPTION()), [live])
  const snapshot = useCallback(() => live?.getSnapshot(), [live])
  const state = useSyncExternalStore(subscribe, snapshot)
  const form: ConfigPageForm | undefined = live && state ? { state, mutate: (ops, revision) => live.mutate(ops, revision) } : undefined
  return <FolderPickerCard form={form} picker={picker} t={t} {...(onChanged ? { onChanged } : {})} />
}

/** The switch as a settings row: its title and hint, what serves a folder pick now, and why the switch is locked, if it is. */
function FolderPickerCard({ form, picker, onChanged, t }: { form: ConfigPageForm | undefined; picker: FolderPickerState | undefined; onChanged?: () => void; t: Translate }): ReactNode {
  const [writing, setWriting] = useState<boolean | undefined>()
  const [notice, setNotice] = useState<string | undefined>()

  const on = writing ?? folderPickerOn(form)
  const change = async (next: boolean): Promise<void> => {
    if (!form || !canWrite(form, writing !== undefined)) return
    setWriting(next)
    setNotice(undefined)
    try {
      const accepted = await form.mutate(folderPickerOps(next), form.state.revision)
      if (accepted) onChanged?.()
      else setNotice(t('picker.not_accepted'))
    } catch (error) {
      setNotice(t('picker.not_reached', { reason: String((error as Error)?.message ?? error) }))
    } finally {
      setWriting(undefined)
    }
  }
  const locked = writing === undefined ? switchLockedWords(form, t) : undefined

  return (
    <section className="drc-section" data-testid="drc-folder-picker">
      <h2 className="drc-section-title">{t('picker.card_title')}</h2>
      <div className="drc-rows">
        <div className="drc-row">
          <div className="drc-row-text">
            <span className="drc-row-title">{t('picker.switch_title')}</span>
            <p className="drc-row-desc">{t('picker.desc')}</p>
            {picker ? (
              <p className="drc-row-desc" data-testid="drc-folder-picker-now">
                {folderPickerWords(picker, t)}
              </p>
            ) : null}
          </div>
          <Switch checked={on} label={t('picker.switch_title')} disabled={!canWrite(form, writing !== undefined)} {...(locked ? { title: locked } : {})} onChange={(next) => void change(next)} />
        </div>
      </div>
      {locked ? <p className="drc-hint">{locked}</p> : null}
      {notice ? <Failure>{notice}</Failure> : null}
    </section>
  )
}
