/**
 * The device key of a tunnel gate (docs/designs/gateway-final-2026-12-03.md): an Ed25519 signing key for
 * the hello credential and an X25519 key, both 32-byte secrets the gate stores as base64, with the codecs
 * the credential uses (base64, base64url, hex, UTF-8). Pure functions that run in Node and in the browser;
 * the Rust gate keeps the same pair in its identity file (crates/drc-client-core/src/identity.rs).
 */
import { randomBytes as nobleRandomBytes } from '@noble/hashes/utils.js'
import { ed25519, x25519 } from '@noble/curves/ed25519.js'

export interface DeviceKeys {
  /** The Ed25519 seed: the signing key of the hello credential (hello-auth.ts). */
  signSk: Uint8Array
  signPk: Uint8Array
  dhSk: Uint8Array
  dhPk: Uint8Array
}

/** Mint a device key: two fresh 32-byte secrets, each with its public key. */
export function createDeviceKeys(random: (length: number) => Uint8Array = randomBytes): DeviceKeys {
  const signSk = random(32)
  const dhSk = random(32)
  return { signSk, signPk: ed25519.getPublicKey(signSk), dhSk, dhPk: x25519.getPublicKey(dhSk) }
}

/** The Ed25519 public key of a 32-byte signing seed (what the hello credential carries as `pub`). */
export function signingPublicKey(signSk: Uint8Array): Uint8Array {
  return ed25519.getPublicKey(signSk)
}

export function randomBytes(length: number): Uint8Array {
  return nobleRandomBytes(length)
}

export function utf8(text: string): Uint8Array {
  return new TextEncoder().encode(text)
}

export function toHex(bytes: Uint8Array): string {
  let out = ''
  for (const byte of bytes) out += byte.toString(16).padStart(2, '0')
  return out
}

/** Standard base64 with padding (what the stored key files use); works in Node and browsers. */
export function toBase64(bytes: Uint8Array): string {
  let binary = ''
  for (let i = 0; i < bytes.length; i += 0x8000) binary += String.fromCharCode(...bytes.subarray(i, i + 0x8000))
  return btoa(binary)
}

export function fromBase64(text: string): Uint8Array {
  const binary = atob(text.trim())
  const out = new Uint8Array(binary.length)
  for (let i = 0; i < binary.length; i++) out[i] = binary.charCodeAt(i)
  return out
}

/** Unpadded base64url (RFC 4648 section 5): the encoding of the hello credential's fields. */
export function toBase64Url(bytes: Uint8Array): string {
  return toBase64(bytes).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '')
}

export function fromBase64Url(text: string): Uint8Array {
  const padded = text.replace(/-/g, '+').replace(/_/g, '/')
  return fromBase64(padded + '='.repeat((4 - (padded.length % 4)) % 4))
}
