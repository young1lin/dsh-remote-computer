// The loopback listener of the official DSH process this gate serves: the Host header and the
// Origin DSH must see on every relayed request. The name of DSH's official cookie derives from
// the Host, so the mint (loopback-auth.ts) and every later request share it.

/** The loopback listener of the official DSH process this gate serves. */
export interface Listener {
  host: string
  port: number
}

export function listener(host: string, port: number): Listener {
  return { host, port }
}

/** 127.0.0.1:3084: the HTTP Host header DSH must see on every request. */
export function authority(of: Listener): string {
  return of.host + ':' + of.port
}

/** http://127.0.0.1:3084: the Origin DSH checks POST APIs against. */
export function origin(of: Listener): string {
  return 'http://' + authority(of)
}
