// 实时推送的状态（src/bus.ts，src/components/TrafficEcg.tsx 上的徽标）。
export const bus = {
  live: '实时',
  reconnecting: '重连中…',
  stale: '未连接',
  error: '实时订阅被拒绝：{code}',
} as const;
