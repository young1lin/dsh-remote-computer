/**
 * bundle-plugin - build the two self-contained bundle halves of the plugin.
 *
 *   dist/bundle/index.js    host half (ESM, package `main`). The plugin's own source, the
 *                           gate library (@dsh-remote-computer/gate) and the shared client
 *                           core (@dsh-remote-computer/client-ts), which the gate imports, are
 *                           inlined from their linked source trees: an installed profile carries
 *                           no sibling packages. `cordis` and every `@deepseek-ai/dsh-*`
 *                           package stay external and are in fact never imported by the host
 *                           source (a second copy of cordis would split the service registry).
 *                           The crypto dependencies of the inlined code (`@noble/hashes`, `@noble/curves`)
 *                           stay external too: they resolve
 *                           from the installed plugin's own node_modules, so each one must be a
 *                           declared dependency of package.json - checked below against the
 *                           bundle's real import list.
 *   dist/bundle/client.cjs  browser half. It MUST be wrapped in
 *                           `window.__ModuleLoader__.load({ id, factory })` with the full
 *                           package name as `id`; the module system looks the row up by
 *                           Loader entry name (= package name) and never registers a
 *                           mismatched id. React comes from the shell's module table and
 *                           must never be inlined (two React copies break hooks).
 *
 * Type checking is not done here (`pnpm typecheck` is); esbuild only bundles.
 */
import { createRequire, isBuiltin } from 'node:module'
import { mkdirSync, readFileSync, rmSync, statSync } from 'node:fs'
import path from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'

const here = path.dirname(fileURLToPath(import.meta.url))
const ROOT = path.join(here, '..')
const OUT_DIR = path.join(ROOT, 'dist', 'bundle')
const OUT_FILE = path.join(OUT_DIR, 'index.js')
const CLIENT_OUT = path.join(OUT_DIR, 'client.cjs')

const manifest = JSON.parse(readFileSync(path.join(ROOT, 'package.json'), 'utf8'))
/** The bundle id and Loader row name: must equal the package name. */
const BUNDLE_ID = manifest.name
const PLUGIN_VERSION = manifest.version
/** What the installed plugin may resolve at run time: its declared dependencies and the Host's own packages. */
const RUNTIME_DEPENDENCIES = new Set(Object.keys(manifest.dependencies ?? {}))

const require = createRequire(path.join(ROOT, 'package.json'))
const { build } = await import(pathToFileURL(require.resolve('esbuild')).href)

rmSync(OUT_DIR, { recursive: true, force: true })
mkdirSync(OUT_DIR, { recursive: true })

const fail = (message) => {
  console.error('[bundle-plugin] ' + message)
  process.exit(1)
}

/** Whether a bare specifier is one the installed plugin may resolve at run time. */
/** The metafile key of an output: its path relative to esbuild's working directory, with forward slashes. */
const outputKey = (file) => path.relative(process.cwd(), file).split(path.sep).join('/')

/** The external imports of one output; a missing key is a bug of this script, never a pass. */
const externalsOf = (result, file) => {
  const output = result.metafile.outputs[outputKey(file)]
  if (!output) fail('no metafile entry for ' + outputKey(file) + '; the keys are ' + Object.keys(result.metafile.outputs).join(', '))
  return output.imports.filter((entry) => entry.external === true)
}

const runtimeAllowed = (specifier) => {
  if (specifier.startsWith('node:') || isBuiltin(specifier)) return true
  if (specifier === 'cordis' || specifier.startsWith('@deepseek-ai/')) return true
  const name = specifier.startsWith('@') ? specifier.split('/').slice(0, 2).join('/') : specifier.split('/')[0]
  return RUNTIME_DEPENDENCIES.has(name)
}

// ── host half ───────────────────────────────────────────────────────────
const host = await build({
  entryPoints: [path.join(ROOT, 'src', 'index.ts')],
  outfile: OUT_FILE,
  bundle: true,
  platform: 'node',
  format: 'esm',
  target: 'node22',
  sourcemap: false,
  minify: false,
  // Everything the running Host provides stays external, and so do the declared crypto dependencies
  // of the inlined gate and client core. The one inlined package is
  // schemastery, a plain schema builder identified by a global symbol, so the bundle resolves
  // no package from the profile for the row's Configure form.
  external: ['cordis', '@deepseek-ai/cordis', '@deepseek-ai/dsh', '@deepseek-ai/dsh-*', '@noble/hashes', '@noble/hashes/*', '@noble/curves', '@noble/curves/*'],
  define: { __DRC_PLUGIN_VERSION__: JSON.stringify(PLUGIN_VERSION) },
  // Inlined CJS libraries may call require('node:...'); give the ESM output a real one.
  banner: {
    js: "import { createRequire as __drcCreateRequire } from 'node:module';const require = __drcCreateRequire(import.meta.url);",
  },
  metafile: true,
  logLevel: 'warning',
})

const hostInputs = Object.keys(host.metafile.inputs)
const inlinedHostPackages = hostInputs
  .filter((entry) => entry.includes('node_modules/'))
  .map((entry) => entry.split('node_modules/').pop())
// Purity gate: only schemastery (and its helper cosmokit) may be inlined from node_modules;
// any other package means a stray import. The gate library and the shared client core are the
// repository's own linked source trees (no node_modules/ segment), inlined on purpose.
for (const pkg of inlinedHostPackages) {
  if (pkg.startsWith('@deepseek-ai/schemastery') || pkg.startsWith('@deepseek-ai/cosmokit')) continue
  fail('host bundle inlines ' + JSON.stringify(pkg) + '; only schemastery may be bundled')
}
// Runtime gate: every external import of the bundle must be a Node builtin, a Host package,
// or a declared dependency of package.json, or the installed plugin would fail to load.
const hostExternal = externalsOf(host, OUT_FILE)
for (const entry of hostExternal) {
  if (entry.path.startsWith('.') || entry.path.startsWith('/')) continue
  if (!runtimeAllowed(entry.path)) fail('index.js imports ' + JSON.stringify(entry.path) + ' at run time; declare it in package.json dependencies or stop importing it')
}
const hostBytes = statSync(OUT_FILE).size

// ── browser half ────────────────────────────────────────────────────────
const client = await build({
  entryPoints: [path.join(ROOT, 'src', 'client', 'main.tsx')],
  outfile: CLIENT_OUT,
  bundle: true,
  platform: 'browser',
  format: 'cjs',
  target: 'chrome120',
  jsx: 'automatic',
  sourcemap: false,
  minify: false,
  // Supplied by the shell's frozen module table. React comes from the table, and so does the
  // baseline UI package the shell always loads (its Button, StateDot and the icons).
  // Baseline keys need no dsh.client.external row (dsh-client-modules README:55).
  external: ['react', 'react/jsx-runtime', 'react-dom', 'react-dom/client', '@deepseek-ai/dsh-client-ui-primitives'],
  define: { __DRC_PLUGIN_VERSION__: JSON.stringify(PLUGIN_VERSION) },
  banner: {
    js:
      'window.__ModuleLoader__.load({\n' +
      '  id: ' + JSON.stringify(BUNDLE_ID) + ',\n' +
      '  factory: (require) => {\n' +
      '    var module = { exports: {} };\n' +
      '    var exports = module.exports;\n',
  },
  footer: { js: '\n    return module.exports;\n  },\n});\n' },
  metafile: true,
  logLevel: 'warning',
})

const clientText = readFileSync(CLIENT_OUT, 'utf8')
const clientBytes = statSync(CLIENT_OUT).size
// Shell shape errors fail the whole web boot, so they are checked on the artifact itself.
const shape = [
  [clientText.startsWith('window.__ModuleLoader__.load({'), 'client.cjs does not start with __ModuleLoader__.load'],
  [clientText.includes('id: ' + JSON.stringify(BUNDLE_ID)), 'client.cjs id is not the package name ' + BUNDLE_ID],
  [clientText.trimEnd().endsWith('});'), 'client.cjs shell is not closed'],
]
for (const [ok, message] of shape) if (!ok) fail(message)
for (const input of Object.keys(client.metafile.inputs)) {
  if (/node_modules\/react(-dom)?\//.test(input)) fail('client.cjs inlines ' + input + '; react must come from the shell module table')
}
const clientExternal = externalsOf(client, CLIENT_OUT)
for (const entry of clientExternal) {
  if (entry.path === 'react' || entry.path === 'react/jsx-runtime' || entry.path.startsWith('react-dom') || entry.path === '@deepseek-ai/dsh-client-ui-primitives') continue
  fail('client.cjs requires ' + JSON.stringify(entry.path) + ' from the module table; it is not a baseline key')
}
// The gate library and the shared client core are inlined from the repository's packages: an
// installed profile carries no sibling packages, so neither bundle may still name them.
for (const [text, name] of [[readFileSync(OUT_FILE, 'utf8'), 'index.js'], [clientText, 'client.cjs']]) {
  for (const linked of ['@dsh-remote-computer/gate', '@dsh-remote-computer/client-ts']) {
    if (text.includes(linked)) fail(name + ' still resolves ' + linked + ' at run time; it must be inlined')
  }
}
console.log(
  '[bundle-plugin] ' +
    path.relative(ROOT, OUT_FILE) +
    ' ' +
    (hostBytes / 1024).toFixed(0) +
    ' KB (inlined: ' +
    (inlinedHostPackages.join(', ') || 'nothing') +
    '; external: ' +
    (hostExternal.map((entry) => entry.path).join(', ') || 'nothing') +
    '), client.cjs ' +
    (clientBytes / 1024).toFixed(0) +
    ' KB',
)
