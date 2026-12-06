// Applies the reader's theme before the first paint, so a dark page never flashes light. It is the rule of
// src/theme.ts written again for a plain blocking script: the Hub's CSP allows no inline script, and a module
// script runs after the first paint. The chosen theme from the browser's storage, else the system preference;
// DSH's dark palette hangs on body[data-ds-dark-theme] (src/dsh-tokens.css). Keep the storage key and the
// attribute the same as src/theme.ts (src/theme.test.ts reads them here).
(function () {
  var systemDark = window.matchMedia('(prefers-color-scheme: dark)').matches;
  var dark = systemDark;
  try {
    var chosen = localStorage.getItem('drc.theme');
    if (chosen === 'dark') dark = true;
    if (chosen === 'light') dark = false;
  } catch (error) {
    // Storage refused: the system preference stands.
  }
  document.body.toggleAttribute('data-ds-dark-theme', dark);
})();
