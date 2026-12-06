// The join link (the contract, "Joining with a ticket"): what a person pastes after the Hub
// issued a ticket to a signed-in account. The Hub's add-machine URL is <origin>/add#ticket=<t>
// (an optional &hub=<key id> is read; the &room= of an earlier release is ignored: the Hub has
// no Rooms since 2026-12-05). A bare code or pasted text with
// whitespace and prose around the link is accepted too. The Hub is derived from the URL's
// origin (http becomes ws, https wss) unless given. A Hub on another machine is reached over TLS
// only (2026-12-05): an http:// or ws:// link or url of a host other than this machine is refused.
import type { Result } from './codec/result.js'

export interface JoinLink {
  /** The ticket itself. */
  ticket: string
  /** The tunnel endpoint the link points at (ws:// or wss://), when the text was a URL. */
  hubWs: string | undefined
  /** The Hub's signing key id the link pins, when it carries one. */
  hubKeyId: string | undefined
}

const TICKET = /^[A-Za-z0-9_-]+$/
const URL_START = /(?:https?|wss?):\/\/[^\s"'<>]+/i

/** The parameters of a URL's query and fragment together (`#ticket=..&hub=..`). */
function paramsOf(url: URL): URLSearchParams {
  return new URLSearchParams(url.search + (url.hash.startsWith('#') ? '&' + url.hash.slice(1) : ''))
}

/** Take a join link apart; a Result for internal callers, a TypeError for the public parseJoin. */
export function parseJoinLink(text: string): Result<JoinLink, string> {
  const trimmed = text.trim()
  if (!trimmed) return { ok: false, error: 'the join link is empty' }
  const found = URL_START.exec(trimmed)
  const url = found === null ? undefined : safeUrl(found[0])
  const at = trimmed.indexOf('ticket=')
  let ticket: string | undefined
  if (at >= 0) ticket = /^[A-Za-z0-9_-]+/.exec(trimmed.slice(at + 'ticket='.length))?.[0]
  else if (url !== undefined) ticket = paramsOf(url).get('ticket') ?? undefined
  if (ticket === undefined || ticket === '') {
    if (at >= 0 || url !== undefined) return { ok: false, error: 'the join link carries no ticket' }
    if (!TICKET.test(trimmed)) return { ok: false, error: 'not a join link or a ticket: no ticket= in it, and it is not a single code' }
    return { ok: true, value: { ticket: trimmed, hubWs: undefined, hubKeyId: undefined } }
  }
  // The link's host only, never the link: it carries the ticket.
  const refusal = url === undefined ? undefined : plainTextRefusal(url, 'the join link')
  if (refusal !== undefined) return { ok: false, error: refusal }
  const params = url === undefined ? undefined : paramsOf(url)
  const hubKeyId = params?.get('hub')
  const hubWs = url === undefined ? undefined : (url.protocol === 'https:' || url.protocol === 'wss:' ? 'wss://' : 'ws://') + url.host
  return { ok: true, value: { ticket, hubWs, hubKeyId: hubKeyId && hubKeyId.length > 0 ? hubKeyId : undefined } }
}

/**
 * Whether a URL's hostname names this machine: localhost, an address of 127.0.0.0/8 or ::1. Only a
 * Hub on this machine may be reached without TLS: the tunnel gives the Hub control of this DSH,
 * and the relayed pages carry the browser's session.
 */
export function isLoopbackHost(hostname: string): boolean {
  const host = hostname.toLowerCase().replace(/^\[|\]$/g, '')
  return host === 'localhost' || host === '::1' || /^127\.\d{1,3}\.\d{1,3}\.\d{1,3}$/.test(host)
}

/** Why a plain-text (http:// or ws://) url of a Hub on another machine is refused; undefined when it is fine. */
function plainTextRefusal(url: URL, what: string): string | undefined {
  if (url.protocol !== 'http:' && url.protocol !== 'ws:') return undefined
  if (isLoopbackHost(url.hostname)) return undefined
  return `${what} names the Hub at ${url.host} over ${url.protocol}//: a Hub on another machine is reached over TLS only (https:// or wss://)`
}

function safeUrl(text: string): URL | undefined {
  try {
    return new URL(text)
  } catch {
    return undefined
  }
}

/** The tunnel endpoint of a Hub url given with or without the /tunnel path. */
export function tunnelUrl(hub: string): Result<string, string> {
  const url = safeUrl(hub.trim())
  if (url === undefined) return { ok: false, error: `the Hub url ${JSON.stringify(hub)} is not a url` }
  if (url.protocol !== 'ws:' && url.protocol !== 'wss:') return { ok: false, error: `the Hub url ${JSON.stringify(hub)} is not a ws:// or wss:// url` }
  const refusal = plainTextRefusal(url, 'the Hub url')
  if (refusal !== undefined) return { ok: false, error: refusal }
  const path = url.pathname.replace(/\/+$/, '')
  if (path !== '' && path !== '/tunnel') return { ok: false, error: `the Hub url ${JSON.stringify(hub)} must name the tunnel path or no path` }
  if (url.hash !== '' || url.search !== '') return { ok: false, error: `the Hub url ${JSON.stringify(hub)} must carry no query or fragment` }
  return { ok: true, value: url.protocol + '//' + url.host + '/tunnel' }
}
