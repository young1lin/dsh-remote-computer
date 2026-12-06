/**
 * Hello credential (docs/designs/gateway-final-2026-12-03.md): the Ed25519 signature a tunnel gate
 * presents in `hello.auth`, so the Hub attributes the connection to a verified device key instead of a
 * declared device id. Pure functions shared by the gate library (Node) and its tests; the Hub's reference
 * is `drc_protocol::hello_auth_statement` (crates/drc-protocol/src/lib.rs), and the Rust gate signs the
 * same statement in crates/drc-client-core/src/hello_auth.rs.
 *
 * Wire shape (JSON):
 *
 *     "auth": { "keyId": "<label>", "pub": "<base64url>", "sig": "<base64url>",
 *               "ts": <ms since the epoch>, "nonce": "<base64url>" }
 *
 * - `pub`   unpadded base64url of the raw 32-byte Ed25519 verifying key (43 characters);
 * - `sig`   unpadded base64url of the 64-byte signature over the statement's UTF-8 bytes (86 characters);
 * - `nonce` unpadded base64url of 32 fresh random bytes per connection; it is signed and the Hub accepts
 *            it once per device, so a captured hello cannot be replayed onto another connection;
 * - `ts`    milliseconds since the epoch, within five minutes of the Hub's clock;
 * - `keyId` a short label derived from the public key (first 8 hex of sha256(pub)); a label only, never
 *            signed: the pinned public key is the identity.
 *
 * The signed statement is one JSON object with exactly five members in the order below and no whitespace
 * (`session`, when given, is the sixth and sits between `room` and `ts`). Node's `JSON.stringify` of an
 * object literal in that order produces exactly these bytes, and serde_json escapes the same set
 * (RFC 8785), so both sides sign identical bytes:
 *
 *     {"deviceId":"<hello.deviceId>","nonce":"<auth.nonce>","role":"<hello.role>","room":"<hello.room>","ts":<auth.ts>}
 *
 * Fixed vectors (RFC 8032 section 7.1, seed 9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60,
 * nonce bytes 00..1f, ts 1700000000000, device dsh-a, role host, room Home), committed on the Rust side in
 * crates/drc-protocol/src/lib.rs (`hello_auth_statement_is_the_fixed_canonical_form`):
 *
 *     pub  11qYAYKxCrfVS_7TyWQHOg7hcvPapiMlrwIaaPcHURo
 *     sig  no63v-4eML7DqJqTgvDJYDh9ME60rOh1sUGIaPgddeIUmPyFCuJ0r3YO8ncKuvQatRKtR92f_L8q9jKyDrc_BQ
 *
 * and the six-member one (the same seed, nonce and ts; `session` = 32 zero bytes, base64url; in
 * crates/hub/src/auth.rs, `a_six_member_statement_verifies_and_the_five_member_one_still_does`):
 *
 *     {"deviceId":"dsh-a","nonce":"AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8","role":"host","room":"Home","session":"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA","ts":1700000000000}
 *     sig  nZRDSHaCqPwzxfIzirHuiMk7NTBEavnafzt1E67aLMrXXF3zoOkv74XmSzgzJvx1D5jiRnXEe86RMn4B8WUTBg
 */
import { ed25519 } from '@noble/curves/ed25519.js'
import { sha256 } from '@noble/hashes/sha2.js'
import { fromBase64Url, randomBytes, toBase64Url, toHex, utf8 } from './keys.js'

/** The role a hello declares: a tunnel gate is a `host`. */
export type Role = 'host' | 'ctrl' | 'both'

/** The hello credential; every field is a wire string or number, never key material. */
export interface HelloAuth {
  /** A label for the key (1..=64 printable characters), never signed: the pinned public key is the identity. */
  keyId: string
  /** Unpadded base64url of the raw 32-byte Ed25519 verifying key. */
  pub: string
  /** Unpadded base64url of the 64-byte Ed25519 signature over the canonical statement. */
  sig: string
  /** Milliseconds since the epoch, within five minutes of the Hub's clock. */
  ts: number
  /** Unpadded base64url of the 32-byte per-connection nonce. */
  nonce: string
  /** A Hub account's login token, the sixth signed member (between `room` and `ts`); absent on the five-member credential. */
  session?: string
}

/** What of the hello the statement binds besides the credential's own nonce and timestamp. */
export interface HelloAuthFields {
  deviceId: string
  role: Role
  room: string
}

/** Raw byte length of the Ed25519 verifying key (`auth.pub`) and of `auth.nonce`. */
export const HELLO_AUTH_KEY_BYTES = 32
/** Raw byte length of the Ed25519 signature (`auth.sig`). */
export const HELLO_AUTH_SIG_BYTES = 64
export const HELLO_AUTH_NONCE_BYTES = 32
/** The signed statement is valid at most this far from the Hub's clock, either direction. */
export const HELLO_AUTH_MAX_SKEW_MS = 5 * 60 * 1000
/** Longest `auth.keyId`. */
export const HELLO_AUTH_KEY_ID_MAX_CHARS = 64
/** Hex characters of sha256(pub) the key label carries. */
export const HELLO_AUTH_KEY_ID_HEX = 8

/** The key label: the first HELLO_AUTH_KEY_ID_HEX hex characters of sha256(public key). A label only. */
export function helloAuthKeyId(publicKey: Uint8Array): string {
  return toHex(sha256(publicKey)).slice(0, HELLO_AUTH_KEY_ID_HEX)
}

/**
 * The canonical statement a credential signs; the signature is Ed25519 over its UTF-8 bytes. Member order
 * is the contract (`drc_protocol::hello_auth_statement`): never reorder the literal or add whitespace.
 * `session`, when given, is the sixth member and sits between `room` and `ts`, the lexical order Rust
 * sorts its members into; omitted, the bytes are the five-member statement.
 */
export function helloAuthStatement(fields: HelloAuthFields, nonce: string, ts: number, session?: string): string {
  // Spreading conditionally keeps the literal's order: deviceId, nonce, role, room, session, ts.
  return JSON.stringify({ deviceId: fields.deviceId, nonce, role: fields.role, room: fields.room, ...(session === undefined ? {} : { session }), ts })
}

export interface HelloAuthOptions {
  /** Milliseconds since the epoch; default now. */
  ts?: number
  /** The 32 per-connection bytes; default secure randomness. Tests pass the vector's bytes. */
  nonce?: Uint8Array
  /**
   * The Hub account's login token (`auth.session`), signed as the sixth member and sent as given;
   * absent, the credential is the five-member one.
   */
  session?: string
}

/**
 * Build the credential of one hello under the 32-byte Ed25519 signing key `signingKey` (a seed, the
 * `signSk` of the device key). Every call signs a fresh nonce and timestamp, so a credential is never reused.
 * Throws a fixed reason (never key material) on a bad nonce or timestamp.
 */
export function buildHelloAuth(signingKey: Uint8Array, fields: HelloAuthFields, options: HelloAuthOptions = {}): HelloAuth {
  const nonce = options.nonce ?? randomBytes(HELLO_AUTH_NONCE_BYTES)
  if (nonce.length !== HELLO_AUTH_NONCE_BYTES) throw new Error('hello auth nonce must be 32 bytes')
  const ts = options.ts ?? Date.now()
  if (!Number.isSafeInteger(ts) || ts < 0) throw new Error('hello auth ts must be a non-negative integer')
  const nonceText = toBase64Url(nonce)
  const publicKey = ed25519.getPublicKey(signingKey)
  const session = options.session
  return {
    keyId: helloAuthKeyId(publicKey),
    pub: toBase64Url(publicKey),
    sig: toBase64Url(ed25519.sign(utf8(helloAuthStatement(fields, nonceText, ts, session)), signingKey)),
    ts,
    nonce: nonceText,
    ...(session === undefined ? {} : { session }),
  }
}

/** The signer a link holds: one device key, a fresh credential per hello. */
export type HelloSigner = (fields: HelloAuthFields) => HelloAuth

export function createHelloSigner(signingKey: Uint8Array): HelloSigner {
  return (fields) => buildHelloAuth(signingKey, fields)
}

/** `text` is unpadded base64url (RFC 4648 section 5) of exactly `bytes` bytes: the Hub's `is_base64url_raw`. */
export function isBase64UrlRaw(text: string, bytes: number): boolean {
  if (!/^[A-Za-z0-9_-]*$/.test(text)) return false
  return text.length === Math.ceil(bytes / 3) * 4 - ((3 - (bytes % 3)) % 4)
}

export type HelloAuthVerdict = { ok: true } | { ok: false; reason: string }

/**
 * Verify a credential the way the Hub does: shape, the timestamp window, then the signature over the
 * statement built from `fields` and the credential's own nonce and timestamp. For tests and probes; the
 * Hub stays the authority and additionally refuses a replayed nonce and a changed key.
 */
export function verifyHelloAuth(auth: unknown, fields: HelloAuthFields, options: { now?: number; maxSkewMs?: number } = {}): HelloAuthVerdict {
  const bad = (reason: string): HelloAuthVerdict => ({ ok: false, reason })
  if (!auth || typeof auth !== 'object') return bad('hello.auth must be an object')
  const a = auth as Record<string, unknown>
  const keyId = a['keyId']
  if (typeof keyId !== 'string' || !keyId || keyId.length > HELLO_AUTH_KEY_ID_MAX_CHARS || /[\u0000-\u001f\u007f-\u009f]/.test(keyId)) return bad('hello.auth.keyId must be 1 to ' + HELLO_AUTH_KEY_ID_MAX_CHARS + ' printable characters')
  const pub = a['pub']
  if (typeof pub !== 'string' || !isBase64UrlRaw(pub, HELLO_AUTH_KEY_BYTES)) return bad('hello.auth.pub must be unpadded base64url of a 32-byte Ed25519 public key')
  const sig = a['sig']
  if (typeof sig !== 'string' || !isBase64UrlRaw(sig, HELLO_AUTH_SIG_BYTES)) return bad('hello.auth.sig must be unpadded base64url of a 64-byte Ed25519 signature')
  const nonce = a['nonce']
  if (typeof nonce !== 'string' || !isBase64UrlRaw(nonce, HELLO_AUTH_NONCE_BYTES)) return bad('hello.auth.nonce must be unpadded base64url of 32 bytes')
  const ts = a['ts']
  if (typeof ts !== 'number' || !Number.isSafeInteger(ts) || ts < 0) return bad('hello.auth.ts must be a non-negative integer (ms since the epoch)')
  // An absent (or null) session is the five-member statement; present, it must have the token's shape the
  // Hub's parser accepts (unpadded base64url of 32 bytes) and it is signed as the sixth member.
  const rawSession = a['session']
  let session: string | undefined
  if (rawSession !== undefined && rawSession !== null) {
    if (typeof rawSession !== 'string') return bad('hello.auth.session must be a string')
    if (!isBase64UrlRaw(rawSession, HELLO_AUTH_NONCE_BYTES)) return bad('hello.auth.session must be unpadded base64url of 32 bytes')
    session = rawSession
  }
  const now = options.now ?? Date.now()
  if (Math.abs(now - ts) > (options.maxSkewMs ?? HELLO_AUTH_MAX_SKEW_MS)) return bad('hello auth timestamp outside the window')
  if (!ed25519.verify(fromBase64Url(sig), utf8(helloAuthStatement(fields, nonce, ts, session)), fromBase64Url(pub))) return bad('hello auth signature invalid')
  return { ok: true }
}
