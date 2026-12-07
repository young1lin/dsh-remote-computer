import { useSyncExternalStore, type ComponentProps } from 'react';

const CHANGE = 'drc:navigate';
const href = () => window.location.pathname + window.location.search;

function subscribe(listener: () => void) {
  window.addEventListener(CHANGE, listener);
  window.addEventListener('popstate', listener);
  return () => {
    window.removeEventListener(CHANGE, listener);
    window.removeEventListener('popstate', listener);
  };
}

export function useRoute() {
  return useSyncExternalStore(subscribe, href);
}

export const USAGE_PATH = { own: '/usage', all: '/usage?scope=all' } as const;
export type UsageScope = keyof typeof USAGE_PATH;

type HubPage = '/machines' | '/add' | '/security' | '/users' | '/activity' | '/login' | '/register' |
  typeof USAGE_PATH[UsageScope];

export function navigate(to: HubPage, replace = false) {
  if (href() === to && !window.location.hash) return;
  if (replace) window.history.replaceState(null, '', to);
  else window.history.pushState(null, '', to);
  window.dispatchEvent(new Event(CHANGE));
  window.scrollTo(0, 0);
}

/** Client navigation is opt-in for Hub links. Relay URLs and browser-modified clicks use the browser. */
export function HubLink({ href: to, onClick, ...props }: Omit<ComponentProps<'a'>, 'href'> & { href: HubPage }) {
  return (
    <a {...props} href={to} onClick={(event) => {
      onClick?.(event);
      if (event.defaultPrevented || event.button !== 0 || event.metaKey || event.ctrlKey ||
          event.shiftKey || event.altKey || props.target || props.download !== undefined) return;
      event.preventDefault();
      navigate(to);
    }} />
  );
}
