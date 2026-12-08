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
