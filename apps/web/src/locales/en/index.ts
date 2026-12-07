// Every English text of the app, one file per area; the key of a text is `<area>.<name>`. A page never holds a
// sentence of its own: it calls the translator of src/i18n/index.ts with a key. src/locales/zh/index.ts is typed
// against this object, so a text missing on either side does not compile.
import { activity } from './activity.ts';
import { add } from './add.ts';
import { bus } from './bus.ts';
import { errors } from './errors.ts';
import { machines } from './machines.ts';
import { prefs } from './prefs.ts';
import { refusal } from './refusal.ts';
import { security } from './security.ts';
import { shell } from './shell.ts';
import { signin } from './signin.ts';
import { traffic } from './traffic.ts';
import { usage } from './usage.ts';
import { users } from './users.ts';

const AREAS = { errors, prefs, shell, signin, security, users, machines, add, refusal, activity, traffic, usage, bus } as const;

/** `<area>.<name>` for every text of the app. */
export type MessageKey = {
  [Area in keyof typeof AREAS]: {
    [Name in keyof (typeof AREAS)[Area] & string]: `${Area & string}.${Name}`;
  }[keyof (typeof AREAS)[Area] & string];
}[keyof typeof AREAS];

/** One flat table from the areas, `<area>.<name>` to text. The argument must hold every area with every English
 * key, so the Chinese table (src/locales/zh/index.ts) cannot lack a text. */
export function flatten(areas: { [Area in keyof typeof AREAS]: Readonly<Record<keyof (typeof AREAS)[Area], string>> }): Record<MessageKey, string> {
  const flat: Record<string, string> = {};
  for (const [area, texts] of Object.entries(areas)) {
    for (const [name, text] of Object.entries(texts as Record<string, string>)) flat[`${area}.${name}`] = text;
  }
  return flat as Record<MessageKey, string>;
}

/** The English texts, by key. */
export const en: Readonly<Record<MessageKey, string>> = flatten(AREAS);
