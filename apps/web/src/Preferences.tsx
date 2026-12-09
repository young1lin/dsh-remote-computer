import { useId, useRef, type ReactNode } from 'react';
import { LOCALES, intlTag, setLocale, useLocale, useT, type Locale } from './i18n';
import { setTheme, useThemeChoice, type ThemeChoice } from './theme';
import { setOpenMode, useOpenModeChoice, type OpenMode } from './open-mode';

function nativeName(locale: Locale): string {
  return new Intl.DisplayNames([locale], { type: 'language' }).of(locale) ?? locale;
}

/** The account entry opens the Hub's own settings, also reachable on the sign-in panel. */
export function Preferences({ account, signOut }: { account?: ReactNode; signOut?: ReactNode }) {
  const t = useT();
  const locale = useLocale();
  const theme = useThemeChoice();
  const openMode = useOpenModeChoice();
  const dialog = useRef<HTMLDialogElement>(null);
  const heading = useId();
  return (
    <div className="prefs">
      <button
        className={account ? 'account shell-control' : 'shell-control prefs-trigger'}
        type="button"
        aria-label={account ? t('prefs.account_settings') : undefined}
        aria-haspopup="dialog"
        title={account ? t('prefs.account_settings') : undefined}
        onClick={() => dialog.current?.showModal()}
      >
        {account ?? <>{nativeName(locale)} <span aria-hidden="true">⌄</span></>}
      </button>
      <dialog
        ref={dialog}
        className="preferences-dialog"
        aria-labelledby={heading}
        onClick={(event) => {
          if (event.target === event.currentTarget) event.currentTarget.close();
        }}
      >
        <div className="preferences-content">
          <header className="preferences-head">
            <h2 id={heading}>{t('prefs.settings')}</h2>
            <button type="button" className="shell-control" aria-label={t('prefs.close')} onClick={() => dialog.current?.close()}>
              <span aria-hidden="true">×</span>
            </button>
          </header>
          <label className="preferences-row">
            <span>{t('prefs.language')}</span>
            <select value={locale} onChange={(event) => setLocale(event.target.value as Locale)}>
              {LOCALES.map((id) => <option key={id} value={id} lang={intlTag(id)}>{nativeName(id)}</option>)}
            </select>
          </label>
          <label className="preferences-row">
            <span>{t('prefs.theme')}</span>
            <select value={theme} onChange={(event) => setTheme(event.target.value as ThemeChoice)}>
              <option value="system">{t('prefs.system')}</option>
              <option value="light">{t('prefs.light')}</option>
              <option value="dark">{t('prefs.dark')}</option>
            </select>
          </label>
          <label className="preferences-row">
            <span>{t('prefs.open_mode')}</span>
            <select value={openMode ?? 'same-tab'} onChange={(event) => setOpenMode(event.target.value as OpenMode)}>
              <option value="same-tab">{t('prefs.open_mode_same')}</option>
              <option value="new-tab">{t('prefs.open_mode_new')}</option>
            </select>
          </label>
          {signOut && <footer className="preferences-footer">{signOut}</footer>}
        </div>
      </dialog>
    </div>
  );
}
