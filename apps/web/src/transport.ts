// How this page was reached, decided before anything else renders (the browser check of the
// sign-in page): the login page refuses to run over plain http from a non-local address, and
// labels the plain loopback as unencrypted. A refusal is a key of the `signin` texts (src/locales)
// with the protocol it names: the sign-in and registration pages put it into words in the reader's
// language, so this file holds no sentence.

import type { MessageKey } from './i18n';

export type Transport = { kind: 'tls' } | { kind: 'dev-loopback' } | { kind: 'refused'; reason: TransportRefusal; protocol: string };

/** The two refusals of the page's own address: keys of the English table (a name that is not one does not compile). */
export type TransportRefusal = Extract<MessageKey, 'signin.transport_plain_http' | 'signin.transport_protocol'>;

export function isLocalhost(hostname: string): boolean {
  return hostname === 'localhost' || hostname === '127.0.0.1' || hostname === '[::1]' || hostname === '::1' || hostname.endsWith('.localhost');
}

export function classifyTransport(location: { protocol: string; hostname: string }): Transport {
  if (location.protocol === 'https:') return { kind: 'tls' };
  if (location.protocol !== 'http:') return { kind: 'refused', reason: 'signin.transport_protocol', protocol: location.protocol };
  if (isLocalhost(location.hostname)) return { kind: 'dev-loopback' };
  return { kind: 'refused', reason: 'signin.transport_plain_http', protocol: location.protocol };
}

/** A retry delay from the Hub (ms) in words: "15 minutes", "1 hour", "24 hours", "45 seconds". */
export function formatRetry(ms: number): string {
  if (ms >= 3_600_000) return `${Math.round(ms / 3_600_000)} hour${ms >= 7_200_000 ? 's' : ''}`;
  if (ms >= 60_000) return `${Math.round(ms / 60_000)} minute${ms >= 120_000 ? 's' : ''}`;
  return `${Math.max(1, Math.round(ms / 1_000))} second${ms >= 2_000 ? 's' : ''}`;
}
