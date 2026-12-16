/**
 * The browser and the system of a User-Agent string, for the Sessions card (2026-12-16): a label for the eye and
 * nothing more. The string changes with every browser update, is the same for every profile of one browser
 * version and says whatever its sender likes, so it helps tell sessions apart and never proves one: the
 * credential is the session cookie, which this page cannot read.
 */

/** A browser: the token it names itself by and the name the reader knows. Checked in order, since a browser
 *  that borrows another's engine names both (Edge and Opera on Chromium end with Chrome and Safari tokens too).
 *  A group catches the token's version; without one the name alone is taken (Safari's token alone is a WebKit
 *  build number, 537.36 in every Chromium string, not a version). */
const BROWSERS: [RegExp, string][] = [
  [/\bEdg(?:e|A|iOS)?\/(\d+)/, 'Edge'],
  [/\bOPR\/(\d+)/, 'Opera'],
  [/\bSamsungBrowser\/(\d+)/, 'Samsung Internet'],
  [/\b(?:Firefox|FxiOS)\/(\d+)/, 'Firefox'],
  [/\b(?:Chrome|CriOS)\/(\d+)/, 'Chrome'],
  [/\bHeadlessChrome\/(\d+)/, 'Headless Chrome'],
  [/\bVersion\/(\d+)[^)]*.*\bSafari\//, 'Safari'],
  [/\bSafari\//, 'Safari'],
];

/** A system: Android and iOS name a kernel too (Linux, Mac OS X), so they come first. */
const SYSTEMS: [RegExp, string][] = [
  [/Windows Phone/, 'Windows Phone'],
  [/Windows NT/, 'Windows'],
  [/\b(?:iPhone|iPad|iPod)\b/, 'iOS'],
  [/\bAndroid\b/, 'Android'],
  [/Mac OS X|Macintosh/, 'macOS'],
  [/\bCrOS\b/, 'ChromeOS'],
  [/\b(?:Linux|X11)\b/, 'Linux'],
];

/** The first rule that matches: its name and the token's major version (the name alone for a rule without a
 *  group), or nothing. */
function first(agent: string, rules: [RegExp, string][]): string | null {
  for (const [pattern, name] of rules) {
    const found = pattern.exec(agent);
    if (found) return found[1] === undefined ? name : `${name} ${found[1]}`;
  }
  return null;
}

/** "Edge 131 · Windows" for a User-Agent the rules know, with the part they do not know left out; the string
 *  itself, cut to 80 characters, when neither the browser nor the system is known; "" without a string. */
export function describeClient(userAgent: string | null | undefined): string {
  if (!userAgent) return '';
  const parts = [first(userAgent, BROWSERS), first(userAgent, SYSTEMS)].filter((part): part is string => part !== null);
  return parts.length > 0 ? parts.join(' · ') : userAgent.slice(0, 80);
}
