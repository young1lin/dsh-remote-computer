import { useEffect, useRef, useState } from 'react';
import type { MachineSummary } from '../api';
import { useT } from '../i18n';
import type { OpenMode } from '../open-mode';

// The first Open's choice of where the machine page lands (owner decision of 2026-12-09): this tab, as the
// line always did, or a new tab. Remembered (the box, checked by default), the choice becomes the stored
// preference the Settings dialog also edits; unremembered, it serves this one open and the next Open asks
// again. Once a preference is stored, Opens follow it without this dialog. The geometry is ProveDialog's
// (.modal/.mask/.panel); Escape and the mask close it, and the focus returns to the row that opened it.
export function OpenModeDialog({ machine, onChoose, onClose }: { machine: MachineSummary; onChoose: (mode: OpenMode, remember: boolean) => void; onClose: () => void }) {
  const t = useT();
  const [remember, setRemember] = useState(true);
  const panel = useRef<HTMLDivElement>(null);
  const opener = useRef<HTMLElement | null>(null);
  const close = useRef(onClose);
  close.current = onClose;
  useEffect(() => {
    opener.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    panel.current?.querySelector<HTMLElement>('footer button')?.focus();
    const onKey = (event: globalThis.KeyboardEvent) => {
      if (event.key === 'Escape') {
        event.preventDefault();
        close.current();
      }
    };
    document.addEventListener('keydown', onKey);
    return () => {
      document.removeEventListener('keydown', onKey);
      opener.current?.focus();
    };
  }, []);
  return (
    <div className="modal" onMouseDown={(event) => { if (event.target === event.currentTarget) onClose(); }}>
      <div className="mask" aria-hidden="true" />
      <div className="panel" role="dialog" aria-modal="true" aria-labelledby="open-mode-title" ref={panel}>
        <div className="panelhead">
          <h2 id="open-mode-title">{t('machines.open_mode_title', { name: machine.name })}</h2>
          <button type="button" className="dialogclose" aria-label={t('add.close')} onClick={onClose}>
            <svg viewBox="0 0 16 16" width="16" aria-hidden="true" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round">
              <path d="M4 4l8 8M12 4l-8 8" />
            </svg>
          </button>
        </div>
        <div className="panelbody">
          <p>{t('machines.open_mode_intro')}</p>
          <label className="check">
            <input type="checkbox" name="remember-mode" checked={remember} onChange={(event) => setRemember(event.target.checked)} />
            <span className="box" aria-hidden="true" />
            {t('machines.open_mode_remember')}
          </label>
          <footer>
            <button type="button" className="secondary" onClick={onClose}>{t('add.cancel')}</button>
            <button type="button" className="secondary" data-testid="open-mode-same" onClick={() => onChoose('same-tab', remember)}>{t('machines.open_mode_same')}</button>
            <button type="button" data-testid="open-mode-new" onClick={() => onChoose('new-tab', remember)}>{t('machines.open_mode_new')}</button>
          </footer>
        </div>
      </div>
    </div>
  );
}
