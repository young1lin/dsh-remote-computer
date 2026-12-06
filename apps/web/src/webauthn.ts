// The browser side of a passkey sign-in and registration (the primary way to sign in; a passkey
// also satisfies the second factor). The Hub issues and verifies the challenges; this file converts
// between the Hub's JSON and WebAuthn's ArrayBuffers (the credential's arrays travel as unpadded
// base64url, the options' byte arrays as JSON numbers) and names, in words for the page, the
// reasons a browser cannot use passkeys on the origin it was opened from. Those words are keys of the
// `security` texts (src/locales): the functions take the page's translator and stay free of React.

import type { Translate } from './i18n';

export interface PublicKeyCredentialJson {
  id: string;
  rawId: string;
  response: {
    clientDataJSON: string;
    authenticatorData: string;
    signature?: string;
    attestationObject?: string;
    userHandle?: string | null;
  };
  type: 'public-key';
  clientExtensionResults: Record<string, unknown>;
  authenticatorAttachment?: string | null;
}

export type Support = { ok: true } | { ok: false; reason: string };

/** Whether the host is an IP literal (v4 or bracketed v6), which browsers refuse as an RP id. */
export function isIpLiteral(hostname: string): boolean {
  return /^\d{1,3}(\.\d{1,3}){3}$/.test(hostname) || /^\[.*\]$/.test(hostname);
}

/**
 * Whether this page can use passkeys. Browsers refuse an IP literal as the relying party id
 * ("This is an invalid domain.", Chromium 158/159), so the Hub must be opened by name: on a
 * developer machine that is http://localhost:<port>. Secure contexts are https and, for
 * development, localhost (and the loopback literals, which fail the name rule above).
 */
export function passkeySupport(location: { protocol: string; hostname: string }, hasWebAuthn: boolean, isSecureContext: boolean, t: Translate): Support {
  const { protocol, hostname } = location;
  if (isIpLiteral(hostname)) {
    return { ok: false, reason: t('security.support_ip_literal', { host: hostname }) };
  }
  if (protocol !== 'https:' && !(hostname === 'localhost' || hostname.endsWith('.localhost'))) {
    return { ok: false, reason: t('security.support_insecure') };
  }
  if (!isSecureContext) {
    return { ok: false, reason: t('security.support_not_secure_context') };
  }
  if (!hasWebAuthn) {
    return { ok: false, reason: t('security.support_no_webauthn') };
  }
  return { ok: true };
}

export function toBase64url(buffer: ArrayBuffer | Uint8Array): string {
  const bytes = buffer instanceof Uint8Array ? buffer : new Uint8Array(buffer);
  let binary = '';
  for (const byte of bytes) binary += String.fromCharCode(byte);
  return btoa(binary).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
}

/** The Hub's byte arrays: JSON numbers, or unpadded base64url. */
export function toArrayBuffer(value: number[] | string): ArrayBuffer {
  if (typeof value === 'string') {
    const binary = atob(value.replace(/-/g, '+').replace(/_/g, '/'));
    const bytes = new Uint8Array(binary.length);
    for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i);
    return bytes.buffer;
  }
  return Uint8Array.from(value).buffer;
}

function descriptors(list: unknown): PublicKeyCredentialDescriptor[] | undefined {
  if (!Array.isArray(list)) return undefined;
  return list.map((entry) => {
    const item = entry as { id: number[] | string; transports?: string[] };
    return { type: 'public-key', id: toArrayBuffer(item.id), transports: item.transports } as PublicKeyCredentialDescriptor;
  });
}

/** The Hub's creation options (its publicKey member) as navigator.credentials.create takes them. */
export function creationOptions(hubOptions: { publicKey: Record<string, unknown> }): PublicKeyCredentialCreationOptions {
  const key = hubOptions.publicKey as { challenge: number[] | string; rp: PublicKeyCredentialRpEntity; user: { id: number[] | string; name: string; displayName: string }; pubKeyCredParams: { type: 'public-key'; alg: number }[]; timeout?: number; excludeCredentials?: unknown; authenticatorSelection?: AuthenticatorSelectionCriteria; attestation?: AttestationConveyancePreference };
  return {
    challenge: toArrayBuffer(key.challenge),
    rp: key.rp,
    user: { id: toArrayBuffer(key.user.id), name: key.user.name, displayName: key.user.displayName },
    pubKeyCredParams: key.pubKeyCredParams,
    timeout: key.timeout,
    excludeCredentials: descriptors(key.excludeCredentials),
    authenticatorSelection: key.authenticatorSelection,
    attestation: key.attestation,
  };
}

/** The Hub's sign-in options (its publicKey member) as navigator.credentials.get takes them. */
export function requestOptions(hubOptions: { publicKey: Record<string, unknown> }): PublicKeyCredentialRequestOptions {
  const key = hubOptions.publicKey as { challenge: number[] | string; timeout?: number; rpId?: string; allowCredentials?: unknown; userVerification?: UserVerificationRequirement };
  return {
    challenge: toArrayBuffer(key.challenge),
    timeout: key.timeout,
    rpId: key.rpId,
    allowCredentials: descriptors(key.allowCredentials),
    userVerification: key.userVerification,
  };
}

/** The credential the browser made, in the Hub's JSON (arrays as unpadded base64url). */
export function credentialJson(credential: PublicKeyCredential): PublicKeyCredentialJson {
  const response = credential.response;
  const attestation = response as AuthenticatorAttestationResponse;
  const assertion = response as AuthenticatorAssertionResponse;
  const json: PublicKeyCredentialJson = {
    id: credential.id,
    rawId: toBase64url(credential.rawId),
    response: {
      clientDataJSON: toBase64url(attestation.clientDataJSON),
      authenticatorData: toBase64url(response instanceof AuthenticatorAssertionResponse ? assertion.authenticatorData : attestation.getAuthenticatorData()),
    },
    type: 'public-key',
    clientExtensionResults: credential.getClientExtensionResults() as Record<string, unknown>,
    authenticatorAttachment: credential.authenticatorAttachment,
  };
  if ('attestationObject' in response) json.response.attestationObject = toBase64url(attestation.attestationObject);
  if ('signature' in response) json.response.signature = toBase64url(assertion.signature);
  if ('userHandle' in response && assertion.userHandle) json.response.userHandle = toBase64url(assertion.userHandle);
  return json;
}

/** A WebAuthn DOMException in words for the page (the user cancelled, the authenticator refused); an
 * error the page threw itself keeps its message after the sentence. */
export function webauthnProblem(caught: unknown, t: Translate): string {
  const name = caught instanceof DOMException ? caught.name : '';
  switch (name) {
    case 'NotAllowedError':
      return t('security.problem_not_allowed');
    case 'SecurityError':
      return t('security.problem_security', { message: caught instanceof DOMException ? caught.message : name });
    case 'InvalidStateError':
      return t('security.problem_invalid_state');
    case 'NotSupportedError':
      return t('security.problem_not_supported');
    case 'AbortError':
      return t('security.problem_aborted');
    default:
      return caught instanceof Error ? t('security.problem_unexpected', { message: caught.message }) : t('security.problem_unknown');
  }
}
