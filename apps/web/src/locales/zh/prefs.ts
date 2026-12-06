import { prefs as english } from '../en/prefs.ts';

/** The Chinese texts of the `prefs` area: every key of the English file. */
export const prefs: Record<keyof typeof english, string> = {
  language: '语言',
  theme: '主题',
  to_light: '切换到浅色主题',
  to_dark: '切换到深色主题',
};
