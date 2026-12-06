/**
 * Ambient types for the DSH shell's baseline module-table key
 * "@deepseek-ai/dsh-client-ui-primitives". The key is not a package on disk: the client
 * bundle keeps it external and the shell's frozen module table resolves it at load time.
 * Only the atoms the Remote Computer page uses are declared here, as DSH 0.2.2-rc.5's built
 * ui-primitives defines them (lib/index.js of the web frontend's source map: Button, Input,
 * Switch, Tag, StateDot, Modal, Toast and three icons).
 */
declare module '@deepseek-ai/dsh-client-ui-primitives' {
  import type { ButtonHTMLAttributes, InputHTMLAttributes, ReactNode } from 'react'

  export type ButtonVariant = 'primary' | 'ghost' | 'outline' | 'toolbar'

  export interface ButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
    variant?: ButtonVariant
    size?: 'md' | 'sm'
    icon?: ReactNode
    className?: string | undefined
    children?: ReactNode
  }

  /** ui-primitives/src/Button.tsx: token-styled button atom (36px md / 28px sm). */
  export function Button(props: ButtonProps): ReactNode

  export type TagTone = 'outline' | 'solid' | 'neutral' | 'quiet' | 'success' | 'info' | 'warning' | 'danger'

  export interface TagProps {
    tone?: TagTone
    className?: string | undefined
    children?: ReactNode
  }

  /** ui-primitives/src/Tag.tsx: read-only 11px badge; tone rides data-tone. */
  export function Tag(props: TagProps): ReactNode

  export type StateDotState = 'done' | 'warning' | 'error' | 'ongoing' | 'idle'

  export interface StateDotProps {
    state: StateDotState
    size?: number | undefined
    className?: string | undefined
    appearance?: 'dot' | 'step'
  }

  /** ui-primitives/src/StateDot.tsx: 10px status dot (14px ring spinner while ongoing). */
  export function StateDot(props: StateDotProps): ReactNode

  export interface IconProps {
    size?: number | undefined
    className?: string | undefined
  }

  /** ui-primitives/src/icons: the link glyph (the native input bar's attach button, the sidebar rows). */
  export function IconLinkOutlineRegular(props: IconProps): ReactNode

  /** The arrow out of the page (the Plugins page's external links). */
  export function IconRightUpOutlineRegular(props: IconProps): ReactNode

  /** The warning glyph (the Plugins page's failure lines, Toast icons). */
  export function IconWarningOutlineRegular(props: IconProps): ReactNode

  export interface SwitchProps {
    checked: boolean
    /** Called with the state the click asks for; the switch is fully controlled. */
    onChange(next: boolean): void
    /** The accessible name (aria-label): the switch has no visible label of its own. */
    label: string
    disabled?: boolean | undefined
    /** Hover text, typically why the switch is locked. */
    title?: string | undefined
    className?: string | undefined
  }

  /** ui-primitives Switch: a 36x20 role=switch button (the Plugins page's and settings rows' toggle). */
  export function Switch(props: SwitchProps): ReactNode

  export interface InputProps extends InputHTMLAttributes<HTMLInputElement> {
    /** Optional 16px leading icon. */
    icon?: ReactNode
    /** Lands on the wrapping span; every other attribute lands on the native input. */
    className?: string | undefined
  }

  /** ui-primitives Input: a 32px text field in a hairline frame. */
  export function Input(props: InputProps): ReactNode

  export interface ModalProps {
    open: boolean
    /** The close command: the close button, Escape or a click on the mask. */
    onClose(): void
    /** The heading, and the dialog's aria-label. */
    title: string
    closeLabel: string
    description?: ReactNode
    children?: ReactNode
    /** The action row (Cancel, then the action). */
    footer?: ReactNode
    className?: string | undefined
    /** 'warning' adds the amber title icon. */
    tone?: 'warning' | undefined
  }

  /** ui-primitives Modal: a centered dialog portaled to the body over a blurred mask. */
  export function Modal(props: ModalProps): ReactNode

  export interface ToastProps {
    text: string
    icon?: ReactNode
    /** 'success' brings the circled green check. */
    tone?: 'success' | undefined
    /** Full-opacity hold before the fade (default 3000 ms). */
    holdMs?: number | undefined
    /** Called once the fade ends: unmount the toast here. */
    onDone(): void
  }

  /** ui-primitives Toast: a floating banner portaled to the body that fades by itself. */
  export function Toast(props: ToastProps): ReactNode
}
