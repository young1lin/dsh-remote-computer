// The DSH launch token and the listener it opens. The token is the owner credential of a DSH
// process: it is parsed, held in memory and never written to a log or an error message. Port of
// crates/gate/src/token.rs.

import { readFileSync } from 'node:fs'

/** Where the launch token comes from when a cookie must be minted. */
export interface TokenSource {
  /** The current token; read again on every call so a rotated file is picked up. */
  token(): Promise<string>
}

/** The loopback listener of the official DSH process this gate serves. */
export interface Listener {
  host: string
  port: number
}

export function listener(host: string, port: number): Listener {
  return { host, port }
}

/** 127.0.0.1:3084: the HTTP Host header DSH must see on every request; the name of the official
 * cookie derives from it, so the mint and every later request share it. */
export function authority(of: Listener): string {
  return of.host + ':' + of.port
}

/** http://127.0.0.1:3084: the Origin DSH checks POST APIs against. */
export function origin(of: Listener): string {
  return 'http://' + authority(of)
}

/** Parse host:port (a name or an IPv4 literal, or [::1]:port). */
export function parseListener(text: string): Listener | undefined {
  const at = text.lastIndexOf(':')
  if (at < 0) return undefined
  const port = Number(text.slice(at + 1))
  const host = text.slice(0, at).replace(/^\[/, '').replace(/\]$/, '')
  if (!host || !Number.isInteger(port) || port < 1 || port > 65535) return undefined
  return { host, port }
}

/** The launch token of a text that carries it: `?token=<value>` (unpadded base64url), as the
 * DSH launch line prints it (`dsh web: http://127.0.0.1:3084/?token=...`). */
export function parseLaunchLine(text: string): string | undefined {
  const found = /\?token=([A-Za-z0-9_-]+)/.exec(text)
  return found === null ? undefined : found[1]
}

/** The token of a text that is either the token itself or a launch line; undefined when neither. */
export function tokenOf(text: string): string | undefined {
  const trimmed = text.trim()
  if (/^[A-Za-z0-9_-]{8,}$/.test(trimmed)) return trimmed
  return parseLaunchLine(trimmed)
}

/** A token read once. */
export function fixedToken(token: string): TokenSource {
  const value = Promise.resolve(token)
  return { token: () => value }
}

/** A token re-read from a file on every call: a supervisor can rotate the file. The file holds
 * the token or the launch line DSH printed. */
export function fileToken(path: string): TokenSource {
  return {
    token: async () => {
      let text: string
      try {
        text = readFileSync(path, 'utf8')
      } catch (error) {
        throw new Error(`cannot read the token file ${path}: ${(error as Error).message}`)
      }
      const token = tokenOf(text)
      if (token === undefined) throw new Error(`the token file ${path} holds neither a token nor a launch line`)
      return token
    },
  }
}

/** A token from an environment variable, read on every call. */
export function envToken(name: string): TokenSource {
  return {
    token: async () => {
      const value = process.env[name] ?? ''
      if (!/^[A-Za-z0-9_-]{8,}$/.test(value)) throw new Error(`the environment variable ${name} holds no token`)
      return value
    },
  }
}
