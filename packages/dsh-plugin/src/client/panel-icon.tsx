import type { ReactNode } from 'react'
import { IconLinkOutlineRegular } from '@deepseek-ai/dsh-client-ui-primitives'

/**
 * Sidebar row icon: the shell's own link glyph, like the Plugins and Tasks rows. The sidebar
 * owns the button, label, and selected state.
 */
export function PanelIcon(props: { size?: number; active?: boolean }): ReactNode {
  return <IconLinkOutlineRegular size={props.size ?? 18} />
}
