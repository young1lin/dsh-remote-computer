import { LOCALES, intlTag, setLocale, useLocale, useT, type Locale } from './i18n';
import { isDark, setTheme, useTheme } from './theme';

// The reader's language and theme: a segmented control of the app's two languages and the theme's icon button
// (the values live in styles.css under .prefs). It stands on the sign-in pages' panel and in the sidebar's foot,
// so a reader who reads no English yet can switch before signing in. Each button names itself for assistive
// technology and is drawn from currentColor like the sidebar's icons (16px outline). Each language is named in
// itself, as the browser names it (Intl.DisplayNames), in every interface language.

const stroke = { fill: 'none', stroke: 'currentColor', strokeWidth: 1.5, strokeLinecap: 'round', strokeLinejoin: 'round' } as const;

function IconSun() {
  return (
    <svg viewBox="0 0 16 16" width="16" height="16" aria-hidden="true" {...stroke}>
      <circle cx="8" cy="8" r="3" />
      <path d="M8 1.5v1.5M8 13v1.5M1.5 8H3M13 8h1.5M3.4 3.4l1 1M11.6 11.6l1 1M12.6 3.4l-1 1M4.4 11.6l-1 1" />
    </svg>
  );
}

function IconMoon() {
  return (
    <svg viewBox="0 0 16 16" width="16" height="16" aria-hidden="true" {...stroke}>
      <path d="M13.5 9.5A6 6 0 0 1 6.5 2.5a6 6 0 1 0 7 7z" />
    </svg>
  );
}

/** The name of a locale written in that locale: the label of its button. */
export function nativeName(locale: Locale): string {
  return new Intl.DisplayNames([locale], { type: 'language' }).of(locale) ?? locale;
}

export function Preferences() {
  const t = useT();
  const locale = useLocale();
  const dark = isDark(useTheme());
  // The button shows the theme a click switches to, and says so.
  const target = dark ? 'prefs.to_light' : 'prefs.to_dark';
  return (
    <div className="prefs">
      <div className="seg" role="group" aria-label={t('prefs.language')}>
        {LOCALES.map((id) => (
          <button
            key={id}
            type="button"
            className="segbtn lang"
            lang={intlTag(id)}
            aria-pressed={locale === id}
            onClick={() => setLocale(id)}
          >
            {nativeName(id)}
          </button>
        ))}
      </div>
      <button type="button" className="segbtn icon" aria-label={t(target)} title={t(target)} onClick={() => setTheme(dark ? 'light' : 'dark')}>
        {dark ? <IconSun /> : <IconMoon />}
      </button>
    </div>
  );
}
