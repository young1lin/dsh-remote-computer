// Load a TypeScript entry (with everything it imports, the shared client package included) as a
// module: the sources use .js specifiers and the client package exports .ts, which Node's type
// stripping cannot resolve by itself: one esbuild bundle in memory, imported from a data url.
import { build } from 'esbuild'
import { dirname, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

export type Module = Record<string, any>

const here = dirname(fileURLToPath(import.meta.url))
/** Paths in a test are relative to test/, not to this helpers folder. */
export const testDir = resolve(here, '..')
const cache = new Map<string, Promise<Module>>()

export function bundle(relative: string): Promise<Module> {
  const entry = resolve(testDir, relative)
  let loaded = cache.get(entry)
  if (!loaded) {
    loaded = build({ entryPoints: [entry], bundle: true, write: false, format: 'esm', platform: 'node', target: 'es2022', logLevel: 'silent' }).then((result) => {
      const text = result.outputFiles[0]?.text ?? ''
      return import('data:text/javascript;base64,' + Buffer.from(text).toString('base64')) as Promise<Module>
    })
    cache.set(entry, loaded)
  }
  return loaded
}
