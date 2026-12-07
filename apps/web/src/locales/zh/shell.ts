import { shell as english } from '../en/shell.ts';

/** The Chinese texts of the `shell` area: every key of the English file. */
export const shell: Record<keyof typeof english, string> = {
  nav_machines: '机器',
  nav_add: '添加机器',
  nav_usage: '我的用量',
  nav_security: '登录安全',
  nav_users: '用户',
  nav_activity: '动态',
  nav_traffic: '流量（全部账号）',
  product: 'Remote Computer',
  role_admin: '管理员',
  role_member: '成员',
  sign_out: '退出登录',
  locked_hint: '请先设置第二验证因素',
  loopback_badge: '开发回环 · 未加密',
  loopback_title: '到 Hub 的连接未加密',
  loading: '加载中…',
};
