import { machines as english } from '../en/machines.ts';

/** The Chinese texts of the `machines` area: every key of the English file. */
export const machines: Record<keyof typeof english, string> = {
  title: '机器',
  intro: '{account} 可以通过 Hub 打开的机器。',
  subject_open: '打开 {name}',
  subject_revoke: '撤销 {name} 的访问权限',
  subject_renew: '续期 {name} 的访问权限',
  heading: '通过 Hub 打开机器上的 DSH',
  empty: '此账号还没有机器。',
  empty_hint: '添加一台机器以生成一次性链接，再把它粘贴到那台机器上的 Remote Computer 插件里。',
  expires_on: '{when} 到期',
  never_expires: '永不过期',
  code: '验证码 {code}',
  no_code: '无验证码：该设备的密钥已不在允许列表中',
  state_pending: '等待你确认',
  state_expired: '已过期',
  state_offline: '离线',
  state_ready: '就绪',
  state_needs_code: '需要验证码',
  confirm: '确认',
  reject: '拒绝',
  opening: '打开中…',
  open: '打开',
  renew: '续期',
  revoke: '撤销',
};
