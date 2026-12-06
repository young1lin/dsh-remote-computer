import { createRoot } from 'react-dom/client';
import { App } from './App';
import './dsh-tokens.css';
import './styles.css';

// The shell's ThemePresenter sets color-scheme on the root and data-ds-dark-theme on the body (DSH
// packages/client/ui-layout/src/client/theme-presenter.ts). The PWA follows the system preference the same way.
const dark = window.matchMedia('(prefers-color-scheme: dark)');
const apply = () => document.body.toggleAttribute('data-ds-dark-theme', dark.matches);
apply();
dark.addEventListener('change', apply);

createRoot(document.getElementById('root')!).render(<App />);
