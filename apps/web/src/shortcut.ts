/** The shell's one keyboard shortcut: the sidebar's toggle, bound as DSH binds its own on the web
 *  (`sidebar.left.toggle` of `@deepseek-ai/dsh-client-ui-layout`, read on 2026-12-08: `KeyB` with the
 *  `primary` modifier and `alt`, active on the page and inside editable regions, passing while another
 *  modal is open). `primary` is Ctrl on Windows and Linux and Cmd on macOS. The guards are DSH's
 *  shortcuts runtime's: a keydown somebody already handled, a held key repeating, an unfinished
 *  composition and AltGr (which reports Ctrl and Alt together) are not the chord. */

export interface ChordEvent {
  code: string;
  ctrlKey: boolean;
  altKey: boolean;
  shiftKey: boolean;
  metaKey: boolean;
  repeat: boolean;
  defaultPrevented: boolean;
  isComposing?: boolean;
  getModifierState?: (key: string) => boolean;
}

const mac = (platform: string) => /mac|iphone|ipad/i.test(platform);

/** Whether a keydown is the sidebar's chord on the platform `navigator.platform` names. */
export function isSidebarShortcut(event: ChordEvent, platform: string): boolean {
  if (event.code !== 'KeyB' || !event.altKey || event.shiftKey || event.defaultPrevented || event.repeat || event.isComposing) return false;
  if (event.getModifierState?.('AltGraph')) return false;
  return mac(platform) ? event.metaKey && !event.ctrlKey : event.ctrlKey && !event.metaKey;
}

/** The chord as an `aria-keyshortcuts` attribute spells it. */
export function shortcutKeys(platform: string): string {
  return mac(platform) ? 'Meta+Alt+B' : 'Control+Alt+B';
}

/** The chord as a control's hint spells it: the same in every language. */
export function shortcutHint(platform: string): string {
  return mac(platform) ? 'Cmd+Alt+B' : 'Ctrl+Alt+B';
}

/** What the recognized chord does. `otherModalOpen` is any open modal besides the narrow window's own
 *  drawer: the settings dialog nested in the drawer, the proof dialog, and so on. While one is open the
 *  chord passes, so closing the drawer can never orphan a modal nested inside it: such a modal would stay
 *  open but unpainted (its ancestor drawer is `display:none`) yet keep the whole document inert, locking
 *  the narrow-screen navigation until Escape or a reload. */
export type ChordAction = 'pass' | 'collapse' | 'expand' | 'open-drawer' | 'close-drawer';

export function chordAction(state: { mobile: boolean; collapsed: boolean; drawerOpen: boolean; otherModalOpen: boolean }): ChordAction {
  if (state.otherModalOpen) return 'pass';
  if (!state.mobile) return state.collapsed ? 'expand' : 'collapse';
  return state.drawerOpen ? 'close-drawer' : 'open-drawer';
}
