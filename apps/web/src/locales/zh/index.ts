// Every Chinese text of the app beside its English original (src/locales/en/index.ts): a text missing here, or
// one with no English original, does not compile. The files under this directory are, beside the other Chinese
// dictionaries and the root README.md, the only place in the repository that holds Chinese (scripts/check-english.mjs).
import { flatten, type MessageKey } from '../en/index.ts';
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

/** The Chinese texts, by key: every area with every English key (flatten's type refuses a missing one). */
export const zh: Readonly<Record<MessageKey, string>> = flatten({ errors, prefs, shell, signin, security, users, machines, add, refusal, activity, traffic, usage, bus });
