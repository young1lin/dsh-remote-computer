import { prefs as english } from '../en/prefs.ts';

export const prefs: Record<keyof typeof english, string> = {
  settings: '设置',
  account_settings: '账号与设置',
  language: '语言',
  theme: '外观',
  system: '跟随系统',
  light: '浅色',
  dark: '深色',
  close: '关闭',
};
