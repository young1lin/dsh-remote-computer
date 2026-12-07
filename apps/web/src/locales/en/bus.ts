// The live feed's states (src/bus.ts, the badge on src/components/TrafficEcg.tsx).
export const bus = {
  live: 'Live',
  reconnecting: 'Reconnecting…',
  stale: 'Not live',
  error: 'Live feed refused: {code}',
} as const;
