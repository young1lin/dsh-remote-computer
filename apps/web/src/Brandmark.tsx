// The product's mark in the shell: the drawing of 'public/favicon.svg' (a monitor with a bezel whose screen
// shows an orca; docs/implement/web-favicon-2026-12-08.md), drawn inline so that it follows the app's theme
// through the shell's classes ('styles.css', '.brandmark') rather than the browser's color scheme. The paths
// are the SVG file's own, kept equal to it by 'brandmark.test.ts': change the drawing in that file and bring
// its elements here. No inline style (the Hub's CSP is 'self' only): 'ink' is the frame, the stand and the
// whale, 'paper' the screen and the whale's white patches.

export function Brandmark() {
  return (
    <svg className="brandmark" viewBox="0 0 32 32" width="24" height="24" aria-hidden="true" focusable="false">
      <rect className="ink" x="2" y="2" width="28" height="22" rx="4" />
      <path className="ink" d="M14 23h4v4h3a1.5 1.5 0 0 1 0 3H11a1.5 1.5 0 0 1 0-3h3z" />
      <rect className="paper" x="4.5" y="4.5" width="23" height="17" rx="1.75" />
      <g transform="translate(.64 .52) scale(.96)">
        <path className="ink" d="M13.35 6.65C9.3 5.75 5.55 8.7 5.55 12.95c0 4.27 3.35 7.55 7.59 7.55 2.14 0 3.86-.56 5.32-1.56 1.48.52 3.87.63 3.76-.25-.05-.35-.9-.73-2.14-1.1 1.87-1.9 3.05-4.13 3.27-6.69 1.98-.35 3.43-1.97 3.31-3.9-.02-.45-.37-.46-.65-.17-.74.83-1.88.49-2.9 1.34-.62-1.26-1.91-1.03-2.4-2.32-.16-.42-.49-.37-.68.1-.6 1.6-.25 2.98 1.16 4.22l-.5 1.21c-2.05-1.23-2.9-2.84-4.18-3.72-.58-.41-.58-.94-.1-1.38.38-.34.24-.62-.27-.62-.98.01-2.02.47-2.79.99z" />
        <path className="paper" d="M7.1 11.21c3.23-.47 6.76 1.7 8.84 5.06.63.99 1.24 1.77 1.9 2.24-1.77.13-3.62-.85-4.8-1.79-1.15-.92-2.37-1.53-2.35-.79.01.52.62 1.08.66 1.55.08.63-.69.73-1.62.25-1.91-1.06-3.26-3.49-2.86-6.17.03-.17.1-.31.23-.35z" />
        <path className="paper" d="M16.8 11.67c.5-.72 1.56-.32 2.42.44.88.77 1.64 1.92 1.16 2.44-.55.6-1.63.24-2.2-.43-.57-.66-1.9-1.72-1.38-2.45z" />
      </g>
    </svg>
  );
}
