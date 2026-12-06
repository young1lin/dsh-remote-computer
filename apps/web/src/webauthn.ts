// The browser side of a passkey sign-in and registration (the primary way to sign in; a passkey
// also satisfies the second factor). The Hub issues and verifies the challenges; this file converts
// between the Hub's JSON and WebAuthn's ArrayBuffers (the credential's arrays travel as unpadded
// base64url, the options' byte arrays as JSON numbers) and names, in words for the page, the
// reasons a browser cannot use passkeys on the origin it was opened from.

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
export function passkeySupport(location: { protocol: string; hostname: string }, hasWebAuthn: boolean, isSecureContext: boolean): Support {
  const { protocol, hostname } = location;
  if (isIpLiteral(hostname)) {
    return { ok: false, reason: `Passkeys need the Hub opened by name, not by IP address: this page is at ${hostname}, and browsers refuse an IP address as a WebAuthn relying party id. Open the Hub at http://localhost:<port> (or its https name) instead.` };
  }
  if (protocol !== 'https:' && !(hostname === 'localhost' || hostname.endsWith('.localhost'))) {
    return { ok: false, reason: 'Passkeys need a secure context. Open the Hub over https (http://localhost also counts on a developer machine).' };
  }
  if (!isSecureContext) {
    return { ok: false, reason: 'This page is not a secure context for the browser, so it cannot use passkeys. Open the Hub over https or on http://localhost.' };
  }
  if (!hasWebAuthn) {
    return { ok: false, reason: 'This browser does not support WebAuthn passkeys (no PublicKeyCredential). Use a current Chrome, Edge, Firefox or Safari.' };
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

/** A WebAuthn DOMException in words for the page (the user cancelled, the authenticator refused). */
export function webauthnProblem(caught: unknown): string {
  const name = caught instanceof DOMException ? caught.name : '';
  switch (name) {
    case 'NotAllowedError':
      return 'The passkey was not used: cancelled, timed out, or refused by the authenticator. Try again and confirm the prompt.';
    case 'SecurityError':
      return `The browser refused the request for this origin (${caught instanceof DOMException ? caught.message : name}). The Hub must be opened by name (http://localhost:<port> or https), not by IP address.`;
    case 'InvalidStateError':
      return 'This passkey already exists here (the Hub excludes registered passkeys). Sign in with it instead.';
    case 'NotSupportedError':
      return 'This authenticator cannot make the kind of passkey the Hub asks for (a resident passkey with user verification). Use a built-in authenticator (Touch ID, Windows Hello, a phone) or a security key that supports them.';
    case 'AbortError':
      return 'The request was superseded by another one. Try again.';
    default:
      return caught instanceof Error ? `The browser could not use a passkey: ${caught.message}` : 'The browser could not use a passkey.';
  }
}
