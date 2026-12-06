/**
 * Styles of the Remote Computer page: one small sheet of its own. Every rule is scoped under
 * .drc-root, or .drc-dialog for the dialogs DSH's Modal portals to the body, so nothing leaks
 * into the shell's own UI. The page follows the layout of DSH's Plugins page
 * (dsh-client-ui-plugin-manager PluginManagerPage.module.css: a 960px column, a 20px title over
 * a 13px intro, 14px section titles) and the rows of its settings (DeveloperToolsRow.module.css:
 * a title and a 12px description beside the control, hairline separators); the colors are the
 * shell's theme tokens (design-platform.css), so the page follows the light or dark theme. The
 * shell's own atoms (Button, Input, Switch, Tag, StateDot, Modal, Toast) draw every control.
 */
export const CSS = `
.drc-root {
  --drc-inset: clamp(24px, 4vw, 48px);
  --drc-t1: var(--dsw-alias-label-primary); --drc-t2: var(--dsw-alias-label-secondary); --drc-t3: var(--dsw-alias-label-tertiary);
  --drc-rule: var(--dsw-alias-border-l2); --drc-plate: var(--dsw-alias-bg-module-platform);
  --drc-link: var(--dsw-alias-state-business-primary); --drc-err: var(--dsw-alias-state-error-primary);
  --drc-mono: var(--dsw-font-mono, var(--ds-font-family-code, ui-monospace, SFMono-Regular, Menlo, monospace));
  box-sizing: border-box; flex: 1; min-width: 0; min-height: 0; height: 100%; overflow: auto;
  padding: 0 var(--drc-inset);
  background: var(--dsw-alias-bg-base); color: var(--drc-t1);
  font-family: var(--dsw-font-family, inherit); font-size: 14px; line-height: 22px; -webkit-font-smoothing: antialiased;
}
@media (max-width: 767px) { .drc-root { --drc-inset: 20px; } }
.drc-root a { color: var(--drc-link); text-decoration: none; overflow-wrap: anywhere; }
.drc-root a:hover { text-decoration: underline; }
.drc-root a:focus-visible { outline: var(--dsw-focus-ring-width, 2px) solid var(--dsw-focus-ring-color, var(--drc-link)); outline-offset: 2px; border-radius: 4px; }
.drc-root code, .drc-dialog code { padding: 2px 6px; border-radius: 4px; background: var(--dsw-alias-bg-module-platform); box-decoration-break: clone; font-family: var(--dsw-font-mono, var(--ds-font-family-code, ui-monospace, SFMono-Regular, Menlo, monospace)); font-size: 12px; }

.drc-root .drc-page { box-sizing: border-box; max-width: 960px; margin: 0 auto; padding: 28px 0 48px; display: flex; flex-direction: column; gap: 32px; }
[data-platform='darwin'] .drc-root .drc-page { padding-top: calc(28px + var(--dsh-frame-top-clearance, 0px)); }

/* The head: title, state tag and intro at the start, the way to the Hub at the end. */
.drc-root .drc-head { display: flex; flex-wrap: wrap; align-items: flex-start; justify-content: space-between; gap: 16px; }
.drc-root .drc-heading { min-width: 0; }
.drc-root .drc-title-row { display: flex; align-items: center; flex-wrap: wrap; gap: 8px; }
.drc-root .drc-title { margin: 0; font-size: 20px; font-weight: 500; line-height: 28px; }
.drc-root .drc-intro { margin: 4px 0 0; font-size: 13px; line-height: 20px; color: var(--drc-t2); }
.drc-root .drc-toolbar { display: flex; align-items: center; gap: 8px; }

/* A section: a 14px title over its rows. */
.drc-root .drc-section { display: flex; flex-direction: column; gap: 8px; min-width: 0; }
.drc-root .drc-section-title { margin: 0; font-size: 14px; font-weight: 500; line-height: 22px; }
.drc-root .drc-section-desc { margin: 0; font-size: 12px; line-height: 18px; color: var(--drc-t2); }

/* The state: its dot and words, the lines under them, the gate's own detail. */
.drc-root .drc-state { display: flex; align-items: center; gap: 8px; font-size: 14px; font-weight: 500; line-height: 22px; }
.drc-root .drc-lines { display: flex; flex-direction: column; gap: 2px; padding-left: 18px; }
.drc-root .drc-line { margin: 0; font-size: 13px; line-height: 20px; color: var(--drc-t2); }
.drc-root .drc-detail { margin: 0; font-size: 12px; line-height: 18px; color: var(--drc-t3); overflow-wrap: anywhere; }
.drc-root .drc-match { display: flex; flex-direction: column; gap: 2px; margin-top: 8px; padding: 14px 16px; border-radius: var(--dsw-radius-lg, 12px); background: var(--drc-plate); }
.drc-root .drc-match small { font-size: 12px; line-height: 18px; color: var(--drc-t2); }
.drc-root .drc-code { font-family: var(--drc-mono); font-size: 30px; font-weight: 500; line-height: 40px; letter-spacing: .06em; font-variant-numeric: tabular-nums; }
.drc-root .drc-match span { font-size: 12px; line-height: 18px; color: var(--drc-t2); }

/* Facts: label at the start, value at the end, one ruled line each (the Plugins page's source facts). */
.drc-root .drc-facts { margin: 8px 0 0; }
.drc-root .drc-facts > div { display: flex; align-items: center; justify-content: space-between; gap: 16px; min-height: 44px; padding: 8px 2px; box-sizing: border-box; border-bottom: 0.5px solid var(--drc-rule); }
.drc-root .drc-facts > div:last-child { border-bottom: 0; }
.drc-root .drc-facts dt { flex: none; font-size: 13px; line-height: 20px; color: var(--drc-t2); }
.drc-root .drc-facts dd { min-width: 0; margin: 0; font-size: 13px; line-height: 20px; text-align: end; overflow-wrap: anywhere; }

/* Settings rows: the title and its description beside the control, hairlines between rows. */
.drc-root .drc-rows { display: flex; flex-direction: column; }
.drc-root .drc-row { display: flex; flex-wrap: wrap; align-items: center; justify-content: space-between; gap: 12px 24px; padding: 14px 0; border-bottom: 0.5px solid var(--drc-rule); }
.drc-root .drc-row:last-child { border-bottom: 0; }
.drc-root .drc-row-text { display: flex; flex: 1 1 280px; flex-direction: column; gap: 4px; min-width: 0; }
.drc-root .drc-row-title { font-size: 14px; line-height: 20px; color: var(--drc-t1); }
.drc-root .drc-row-desc { margin: 0; font-size: 12px; line-height: 18px; color: var(--drc-t2); }
.drc-root .drc-row-end { display: flex; flex: none; align-items: center; gap: 8px; max-width: 100%; }
.drc-root .drc-name-input { width: 240px; max-width: 100%; }

/* The join field: the link across the column, the button at its end. */
.drc-root .drc-join { display: flex; align-items: center; gap: 8px; margin-top: 4px; }
.drc-root .drc-join .drc-link-input { flex: 1; min-width: 0; }

/* A failure line (the Plugins page's .failure): the warning glyph and the reason in the error color. */
.drc-root .drc-failure { display: flex; align-items: flex-start; gap: 8px; margin: 0; font-size: 13px; line-height: 20px; color: var(--drc-err); overflow-wrap: anywhere; }
.drc-root .drc-failure > svg { flex: none; margin-top: 2px; }
.drc-root .drc-hint { margin: 0; font-size: 12px; line-height: 18px; color: var(--drc-t3); }
.drc-root .drc-loading { margin: 0; font-size: 13px; line-height: 20px; color: var(--drc-t3); }
/* Leave: an outline button in the error color (the outline's stroke is the button's own variable). */
.drc-root .drc-danger { color: var(--drc-err); --dsh-button-outline-color: color-mix(in srgb, var(--dsw-alias-state-error-primary) 45%, transparent); }

/* The dialogs DSH's Modal portals to the body. */
.drc-dialog .drc-dialog-text { margin: 0; font-size: 14px; line-height: 22px; color: var(--dsw-alias-label-secondary); overflow-wrap: anywhere; }

/* The row's Configure page sits inside the Plugins page: no own height, scroll, inset or background. */
.drc-root.drc-embedded { flex: none; height: auto; overflow: visible; padding: 0; background: transparent; display: flex; flex-direction: column; gap: 12px; }`

const STYLE_ID = 'dsh-remote-computer-style'
let users = 0

/** Inject the stylesheet once; remove it when the last consumer releases it (plugin unload releases its panel). */
export function acquireStyle(): () => void {
  users += 1
  if (!document.getElementById(STYLE_ID)) {
    const tag = document.createElement('style')
    tag.id = STYLE_ID
    tag.setAttribute('data-plugin-css', 'dsh-remote-computer')
    tag.textContent = CSS
    document.head.appendChild(tag)
  }
  let released = false
  return () => {
    if (released) return
    released = true
    users -= 1
    if (users === 0) document.getElementById(STYLE_ID)?.remove()
  }
}
