// The Hub's answer to a failed request in the reader's language. The Hub's own messages are English (its API
// is the same for every client), so the app puts the codes a reader can meet into words itself (the `errors`
// texts) and shows the Hub's message for any other code: a developer-shaped refusal ("Expected JSON { ... }")
// stays as the Hub wrote it.
import { ApiError } from './api-error.ts';
import { hasText, type Translate } from './i18n/index.ts';

/** The params a text is filled with: the lockout's minutes, from the retry hint the Hub sends with the code. */
function paramsOf(error: ApiError): Record<string, string | number> | undefined {
  return error.code === 'locked' && error.retryAfterMs !== null ? { minutes: Math.ceil(error.retryAfterMs / 60_000) } : undefined;
}

/** The refusal of a caught request: the app's text for a code it knows, else the Hub's message, else the fallback. */
export function apiMessage(caught: unknown, t: Translate): string {
  if (!(caught instanceof ApiError)) return t('errors.no_answer');
  const key = `errors.${caught.code}`;
  return hasText(key) ? t(key, paramsOf(caught)) : caught.message;
}

/** The join refusals in words (owner rule of 2026-12-03 21:10); every other code as `apiMessage` puts it. */
export function joinMessage(caught: unknown, t: Translate): string {
  if (caught instanceof ApiError && caught.code === 'match_code_wrong') return t('errors.join_code_mismatch');
  if (caught instanceof ApiError && caught.code === 'join_expired') return t('errors.join_time_over');
  return apiMessage(caught, t);
}
