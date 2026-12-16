import { useEffect, useState } from 'react';
import { api, Whoami } from './api';

export type Session = { state: 'loading' } | { state: 'anonymous' } | { state: 'signed-in'; whoami: Whoami };
export type SignedIn = Extract<Session, { state: 'signed-in' }>;

/** Whether this device is trusted, a remembered proof being live (owner decision of 2026-12-16: seven days): the Hub
 *  reports one only while it lasts and from the address that proved, and the page also checks the time itself, since
 *  whoami was read when the page mounted. */
export function rememberedProofLive(whoami: Whoami): boolean {
  return whoami.rememberedProofUntil !== null && whoami.rememberedProofUntil > Date.now();
}

/** Whether the sign-in's own proof may still open one machine on this device (owner decision of 2026-12-15): the
 *  Hub reports it until an Open spends it, and the page checks the time itself, as for the trust. */
export function signInProofLive(whoami: Whoami): boolean {
  return whoami.signInProofUntil !== null && whoami.signInProofUntil > Date.now();
}

// The current session: whoami once on mount, and again whenever the page asks (after login
// or logout). The cookie is HttpOnly, so the page cannot read it: the Hub is asked. Any
// refusal (no cookie, expired, disabled, or the Hub without accounts) is "anonymous".
export function useSession() {
  const [session, setSession] = useState<Session>({ state: 'loading' });
  const [version, setVersion] = useState(0);
  useEffect(() => {
    let cancelled = false;
    api
      .whoami()
      .then((whoami) => {
        if (!cancelled) setSession({ state: 'signed-in', whoami });
      })
      .catch(() => {
        if (!cancelled) setSession({ state: 'anonymous' });
      });
    return () => {
      cancelled = true;
    };
  }, [version]);
  return { session, refresh: () => setVersion((v) => v + 1) };
}
