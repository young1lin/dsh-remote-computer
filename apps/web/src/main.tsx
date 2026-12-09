import { createRoot } from 'react-dom/client';
import { App } from './App';
import { initI18n } from './i18n';
import { initTheme } from './theme';
import { initOpenMode } from './open-mode';
import './dsh-tokens.css';
import './styles.css';

// public/assets/theme-init.js applied the theme before this module ran (the same attribute DSH's own
// ThemePresenter sets: packages/client/ui-layout theme-presenter.ts); from here the app follows the system
// preference while the reader chose nothing, the choice made in another tab, and the reader's language.
initI18n();
initTheme();
initOpenMode();

createRoot(document.getElementById('root')!).render(<App />);
