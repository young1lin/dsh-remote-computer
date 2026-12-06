// What a failed request to the Hub carries (crates/hub/src/router.rs api_error: `{ error: <code>, message,
// retryAfterMs? }`), kept apart from the API so the translated words of a failure (src/api-message.ts) can read a
// refusal without a cycle through every call of the API.
export class ApiError extends Error {
  readonly status: number;
  readonly code: string;
  readonly retryAfterMs: number | null;
  constructor(status: number, code: string, message: string, retryAfterMs: number | null) {
    super(message);
    this.status = status;
    this.code = code;
    this.retryAfterMs = retryAfterMs;
  }
}

// The words of a failed request are the reader's language, not the Hub's English: src/api-message.ts.
export { apiMessage as messageOf, joinMessage as joinRefusal } from './api-message.ts';
