// packages/dsh-plugin/tests/bundle.mjs
// Load one TypeScript entry of the plugin in memory: the sources import their siblings with .js
// specifiers, which Node's type stripping cannot resolve, so the entry is bundled with esbuild
// (write: false) and imported from a data: URL. A test that must not touch the gate library
// aliases '@dsh-remote-computer/gate' to tests/doubles/gate-stub.ts.
import { build } from "esbuild";
import path from "node:path";
import { fileURLToPath } from "node:url";

export const ROOT = fileURLToPath(new URL("..", import.meta.url));

/** Bundle an entry (relative to the package root) and import it. */
export async function loadModule(entry, options = {}) {
  const result = await build({
    entryPoints: [path.isAbsolute(entry) ? entry : path.join(ROOT, entry)],
    bundle: true,
    format: "esm",
    platform: "node",
    target: "node22",
    write: false,
    logLevel: "silent",
    ...(options.alias ? { alias: options.alias } : {}),
  });
  const code = result.outputFiles[0].text;
  return import("data:text/javascript;base64," + Buffer.from(code).toString("base64"));
}

export const GATE_STUB = { "@dsh-remote-computer/gate": path.join(ROOT, "tests", "doubles", "gate-stub.ts") };

/** A logger that records what it is told, so a test can read the Host's log lines back. */
export function recordingLogger() {
  const lines = { info: [], warn: [], error: [], debug: [] };
  return {
    lines,
    logger: {
      info: (...args) => void lines.info.push(args.map(String).join(" ")),
      warn: (...args) => void lines.warn.push(args.map(String).join(" ")),
      error: (...args) => void lines.error.push(args.map(String).join(" ")),
      debug: (...args) => void lines.debug.push(args.map(String).join(" ")),
    },
  };
}
