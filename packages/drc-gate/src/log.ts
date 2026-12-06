// Diagnostics that never carry a secret. Every line goes through a Redactor: the token pattern
// of the DSH launch line (token=<value>) and every secret a component registered (the token, the
// official cookie) become <redacted>. The default logger writes to stderr with the program's
// prefix; a silent one is the default of every component, so a library user decides what is seen.

/** Replaces the launch token and the registered secrets in any text. */
export class Redactor {
  private readonly secrets: string[] = []

  /** Register a secret (the launch token, a cookie pair): it never appears in a log line again. */
  hide(secret: string): void {
    if (secret.length >= 6 && !this.secrets.includes(secret)) this.secrets.push(secret)
  }

  /** The text with the token pattern and every registered secret replaced. */
  text(text: string): string {
    let out = text.replace(/token=[A-Za-z0-9_-]+/g, 'token=<redacted>')
    for (const secret of this.secrets) if (out.includes(secret)) out = out.split(secret).join('<redacted>')
    return out
  }
}

/** The redactor every secret of this process is registered with (the launch token, the official
 * cookie, the plugin's private header value, the join ticket); the gate's logger uses it. */
export const sharedRedactor = new Redactor()

/** The log surface of every component; two levels, one line each. */
export interface Logger {
  info(message: string): void
  warn(message: string): void
}

/** A logger that redacts and prints to stderr with the gate's prefix. */
export function stderrLogger(redactor: Redactor, prefix = 'dsh-gate:'): Logger {
  return {
    info: (message) => process.stderr.write(prefix + ' ' + redactor.text(message) + '\n'),
    warn: (message) => process.stderr.write(prefix + ' ' + redactor.text(message) + '\n'),
  }
}

/** The default: nothing is printed. */
export const silentLogger: Logger = { info: () => {}, warn: () => {} }

/** A logger that keeps every line for a test, redacted like the real one. */
export function recordingLogger(redactor: Redactor): Logger & { lines: string[] } {
  const logger = { lines: [] as string[], info(message: string) { logger.lines.push('info: ' + redactor.text(message)) }, warn(message: string) { logger.lines.push('warn: ' + redactor.text(message)) } }
  return logger
}
