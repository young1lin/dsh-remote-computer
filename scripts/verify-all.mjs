#!/usr/bin/env node
// verify-all - the one-command verification entry: every gate of the repository, one after another.
//
//   node scripts/verify-all.mjs                    # every gate, serial
//   node scripts/verify-all.mjs --only rust        # one gate (comma separated, repeatable)
//   node scripts/verify-all.mjs --skip rust        # everything but one gate
//   node scripts/verify-all.mjs --list             # the gates
//   node scripts/verify-all.mjs --verbose          # stream every gate's output to the console too
//
// Rules (the owner's CPU discipline): never two heavy jobs at once, never a retry, cargo -j 4.
// Every gate writes .local/verify/<timestamp>/<nn>-<gate>.log; a run ends with a summary table and
// summary.md / summary.json in the same folder. Exit 0 when every selected gate passed or was
// skipped, 1 when one failed, 2 on a usage error.
//
// Gates, in run order (each gate is its own group; `all` selects every gate):
//   docs       scripts/check-doc-links.mjs, scripts/check-english.mjs (the scan and its --self-test),
//              .agents/skills/drc-verify/scripts/check_skills.py and scripts/check-no-private.mjs (the
//              scan and its --self-test): local links, English-only files, well-formed skills, no
//              private or machine-local data. Light: it runs first.
//   client-ts  packages/drc-client-ts: tsc.
//   gate       packages/drc-gate: tsc, then node --test (the gate library against an in-process
//              fake Hub and a fake DSH).
//   web        apps/web: node --test of the pure helpers, tsc, vite build. The dist is what the Hub
//              embeds at compile time (crates/hub/build.rs), so the app is built before the Hub.
//   plugin     packages/dsh-plugin: tsc for the host half and the client half, node --test tests/,
//              scripts/bundle-plugin.mjs (it inlines the two packages above).
//   rust       cargo test --workspace -j 4: the Hub, drc-protocol, page-tunnel, drc-client-core and
//              the Rust gate. The Hub's PostgreSQL-backed tests (crates/hub/tests) run only when
//              DRC_PG_URL is set, in the environment cargo sees or in a .env file up to two levels
//              above crates/hub; without it they print `skipped`, and that is not a pass of
//              persistence.
//
// Environment knobs (all optional):
//   DRC_CARGO_VIA=wsl|native   how cargo runs: through WSL on Windows when wsl.exe exists (the
//                              default there), natively everywhere else
//   DRC_WSL_DISTRO             the WSL distribution for the above (default Ubuntu-26.04)
//   DRC_WSL_REPO               the repository path inside WSL (default /mnt/<drive>/<this path>)
//   DRC_CARGO_TARGET_DIR       cargo target dir (default ~/target-drc through WSL, cargo's default native)
//   DRC_CARGO_JOBS             cargo -j (default 4)
//   DRC_PYTHON                 the Python executable of the skills check (default python)
//   DRC_VERIFY_TIMEOUT         per-gate timeout in seconds (default 3600); a timed-out gate fails
//   DRC_VERIFY_DIR             where the run folders go (default .local/verify)
import { spawn, spawnSync } from 'node:child_process'
import { closeSync, existsSync, mkdirSync, openSync, readFileSync, writeFileSync, writeSync } from 'node:fs'
import { dirname, join, relative, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const repo = resolve(dirname(fileURLToPath(import.meta.url)), '..')
const node = process.execPath
const windows = process.platform === 'win32'
const argv = process.argv.slice(2)
const values = (name) => argv.flatMap((a, i) => (a === name && argv[i + 1] ? [argv[i + 1]] : []))
const has = (name) => argv.includes(name)
const usage = () => {
  console.log(readFileSync(fileURLToPath(import.meta.url), 'utf8').split('\n').filter((l) => l.startsWith('//')).map((l) => l.slice(3)).join('\n'))
  process.exit(2)
}
if (has('--help') || has('-h')) usage()

const env = process.env
const wslAvailable = windows && spawnSync('where.exe', ['wsl.exe'], { encoding: 'utf8' }).status === 0
const cfg = {
  cargoVia: env.DRC_CARGO_VIA ?? (windows && wslAvailable ? 'wsl' : 'native'),
  wslDistro: env.DRC_WSL_DISTRO ?? 'Ubuntu-26.04',
  wslRepo: env.DRC_WSL_REPO ?? (windows ? '/mnt/' + repo[0].toLowerCase() + '/' + repo.slice(3).replace(/\\/g, '/') : repo),
  cargoTargetDir: env.DRC_CARGO_TARGET_DIR ?? '',
  jobs: env.DRC_CARGO_JOBS ?? '4',
  python: env.DRC_PYTHON ?? 'python',
  timeoutMs: Number(env.DRC_VERIFY_TIMEOUT ?? 3600) * 1000,
  verifyDir: resolve(repo, env.DRC_VERIFY_DIR ?? '.local/verify'),
}
if (!['wsl', 'native'].includes(cfg.cargoVia)) {
  console.error('DRC_CARGO_VIA must be wsl or native, not ' + JSON.stringify(cfg.cargoVia))
  process.exit(2)
}
if (cfg.cargoVia === 'wsl' && !wslAvailable) {
  console.error('DRC_CARGO_VIA=wsl but wsl.exe is not on PATH')
  process.exit(2)
}

const clientTs = join(repo, 'packages', 'drc-client-ts')
const gate = join(repo, 'packages', 'drc-gate')
const plugin = join(repo, 'packages', 'dsh-plugin')
const web = join(repo, 'apps', 'web')
const runInWsl = cfg.cargoVia === 'wsl'
const wslPrelude = 'set -o pipefail; export PATH="$HOME/.cargo/bin:$PATH"; export CARGO_TARGET_DIR="' + (cfg.cargoTargetDir || '$HOME/target-drc') + '"; '
const wslStep = (command, label) => ({ label, cmd: 'wsl.exe', args: ['-d', cfg.wslDistro, '--', 'bash', '-lc', wslPrelude + "cd '" + cfg.wslRepo + "' && " + command], via: 'wsl' })
const nativeStep = (args, label, extraEnv = {}) => ({ label, cmd: 'cargo', args, cwd: repo, env: extraEnv })
/** A cargo invocation through the configured route; the repo's rustc wrapper is disabled explicitly. */
const cargo = (args, label) => {
  // Cargo's own flags must come before the `--` that separates a test binary's arguments.
  const cut = args.indexOf('--')
  const full = cut < 0 ? [...args, '--config', 'build.rustc-wrapper=""'] : [...args.slice(0, cut), '--config', 'build.rustc-wrapper=""', ...args.slice(cut)]
  if (runInWsl) return wslStep('cargo ' + full.map((a) => (a.includes('"') ? "'" + a + "'" : a)).join(' '), label)
  return nativeStep(full, label, cfg.cargoTargetDir ? { CARGO_TARGET_DIR: cfg.cargoTargetDir } : {})
}
/** `tsc -p <project>` with the TypeScript a package installed under its own node_modules, run by this Node. */
const tsc = (cwd, project = 'tsconfig.json') => ({ label: 'tsc -p ' + project, cmd: node, args: [join(cwd, 'node_modules', 'typescript', 'bin', 'tsc'), '-p', project], cwd })

// ---- gates ------------------------------------------------------------------------------

const gates = [
  {
    id: 'docs', title: 'Docs: local Markdown links, English-only files, well-formed skills, no private data', group: 'docs',
    steps: () => [
      { label: 'check-doc-links', cmd: node, args: ['scripts/check-doc-links.mjs'], cwd: repo },
      { label: 'check-english', cmd: node, args: ['scripts/check-english.mjs'], cwd: repo },
      { label: 'check-english-self-test', cmd: node, args: ['scripts/check-english.mjs', '--self-test'], cwd: repo },
      { label: 'check_skills.py', cmd: cfg.python, args: ['.agents/skills/drc-verify/scripts/check_skills.py'], cwd: repo },
      { label: 'check-no-private', cmd: node, args: ['scripts/check-no-private.mjs'], cwd: repo },
      { label: 'check-no-private-self-test', cmd: node, args: ['scripts/check-no-private.mjs', '--self-test'], cwd: repo },
    ],
  },
  {
    id: 'client-ts', title: 'Shared TypeScript (packages/drc-client-ts): tsc', group: 'client-ts',
    steps: () => [tsc(clientTs)],
  },
  {
    id: 'gate', title: 'Gate library (packages/drc-gate): tsc, node --test', group: 'gate',
    steps: () => [
      tsc(gate),
      { label: 'node --test test/*.test.ts', cmd: node, args: ['--test', 'test/*.test.ts'], cwd: gate },
    ],
  },
  {
    id: 'web', title: "Hub web app (apps/web): node --test, tsc, vite build (the dist the Hub embeds)", group: 'web',
    steps: () => [
      { label: 'node --test src/*.test.ts', cmd: node, args: ['--test', 'src/*.test.ts'], cwd: web },
      tsc(web),
      { label: 'vite build', cmd: node, args: [join(web, 'node_modules', 'vite', 'bin', 'vite.js'), 'build'], cwd: web },
    ],
  },
  {
    id: 'plugin', title: 'Plugin (packages/dsh-plugin): tsc host + client, node --test, bundle', group: 'plugin',
    steps: () => [
      tsc(plugin),
      tsc(plugin, 'tsconfig.client.json'),
      { label: 'node --test tests/*.test.mjs', cmd: node, args: ['--test', '--test-timeout=30000', 'tests/*.test.mjs'], cwd: plugin },
      { label: 'bundle-plugin.mjs', cmd: node, args: ['scripts/bundle-plugin.mjs'], cwd: plugin },
    ],
  },
  {
    id: 'rust', title: 'Rust workspace: cargo test --workspace -j ' + cfg.jobs + ' (PostgreSQL-backed Hub tests need DRC_PG_URL)', group: 'rust',
    steps: () => [cargo(['test', '--workspace', '-j', cfg.jobs], 'cargo test --workspace')],
  },
]
const groups = Object.fromEntries(gates.map((g) => [g.id, g.id]))
const expand = (token) => (gates.some((g) => g.id === token) ? [token] : token === 'all' ? gates.map((g) => g.id) : groups[token] ? gates.filter((g) => g.group === groups[token]).map((g) => g.id) : [])

if (has('--list')) {
  console.log('gates (run order):')
  for (const g of gates) console.log('  ' + g.id.padEnd(12) + '  ' + g.title)
  console.log('groups: ' + gates.map((g) => g.id).join(', ') + ', all')
  process.exit(0)
}
const only = values('--only').flatMap((v) => v.split(',')).map((s) => s.trim()).filter(Boolean)
const skip = values('--skip').flatMap((v) => v.split(',')).map((s) => s.trim()).filter(Boolean)
for (const token of [...only, ...skip]) {
  if (expand(token).length === 0) {
    console.error('unknown gate or group ' + JSON.stringify(token) + '; --list shows them')
    process.exit(2)
  }
}
const selected = gates.filter((g) => (only.length ? only.flatMap(expand).includes(g.id) : true) && !skip.flatMap(expand).includes(g.id))
if (selected.length === 0) {
  console.error('no gate selected by ' + argv.join(' ') + '; --list shows the gates')
  process.exit(2)
}
const verbose = has('--verbose')

// ---- runner -----------------------------------------------------------------------------

const pad = (n, w) => String(n).padStart(w, '0')
const stamp = (d) => [d.getFullYear(), pad(d.getMonth() + 1, 2), pad(d.getDate(), 2)].join('') + '-' + [pad(d.getHours(), 2), pad(d.getMinutes(), 2), pad(d.getSeconds(), 2)].join('')
const fmt = (seconds) => (seconds >= 60 ? Math.floor(seconds / 60) + 'm ' + pad(Math.round(seconds % 60), 2) + 's' : seconds.toFixed(1) + 's')
const killTree = (child, via) => {
  if (windows) spawnSync('taskkill', ['/pid', String(child.pid), '/T', '/F'], { encoding: 'utf8' })
  else { try { process.kill(-child.pid, 'SIGKILL') } catch {} }
  if (via === 'wsl') spawnSync('wsl.exe', ['-d', cfg.wslDistro, '--', 'pkill', '-x', 'cargo'], { encoding: 'utf8' })
}
const runStep = (step, log) => new Promise((done) => {
  const started = Date.now()
  const fd = openSync(log, 'a')
  const shown = [step.cmd, ...(step.args ?? [])].join(' ')
  const inDir = step.cwd && step.cwd !== repo ? relative(repo, step.cwd) : ''
  writeSync(fd, '\n$ ' + shown + (inDir ? '   (in ' + inDir + ')' : '') + '\n')
  const child = spawn(step.cmd, step.args ?? [], { cwd: step.cwd ?? repo, env: { ...env, ...(step.env ?? {}) }, windowsHide: true, detached: !windows, shell: step.shell ?? false, stdio: ['ignore', 'pipe', 'pipe'] })
  let timedOut = false
  const timer = setTimeout(() => { timedOut = true; killTree(child, step.via) }, cfg.timeoutMs)
  // wsl.exe prints its localhost-proxy warning in UTF-16 when stdout is a pipe; the NUL bytes go, so the log stays readable.
  const sink = (chunk) => {
    const data = step.via === 'wsl' ? Buffer.from(chunk).toString('utf8').replace(/\u0000/g, '') : chunk
    writeSync(fd, data)
    if (verbose) process.stdout.write(data)
  }
  child.stdout.on('data', sink)
  child.stderr.on('data', sink)
  child.on('error', (error) => writeSync(fd, '\nspawn error: ' + error.message + '\n'))
  child.on('close', (code, signal) => {
    clearTimeout(timer)
    closeSync(fd)
    done({ label: step.label, command: shown, exitCode: code, signal, timedOut, seconds: (Date.now() - started) / 1000 })
  })
})
const tail = (log, lines = 12) => readFileSync(log, 'utf8').trimEnd().split('\n').slice(-lines).join('\n')

const runDir = join(cfg.verifyDir, stamp(new Date()))
mkdirSync(runDir, { recursive: true })
console.log('verify-all ' + stamp(new Date()) + '  cargo via ' + cfg.cargoVia + (runInWsl ? ' (' + cfg.wslDistro + ')' : '') + '  gates: ' + selected.length + ' of ' + gates.length)
console.log('logs: ' + relative(repo, runDir) + '\n')
const results = []
let index = 0
for (const gate of selected) {
  index += 1
  const log = join(runDir, pad(index, 2) + '-' + gate.id + '.log')
  const started = Date.now()
  process.stdout.write(pad(index, 2) + ' ' + gate.id.padEnd(12) + ' ')
  const result = { id: gate.id, title: gate.title, group: gate.group, status: 'PASS', note: '', steps: [], log: relative(repo, log).replace(/\\/g, '/') }
  try {
    for (const step of gate.steps()) {
      const outcome = await runStep(step, log)
      result.steps.push({ label: outcome.label, command: outcome.command, exitCode: outcome.exitCode, seconds: Math.round(outcome.seconds * 10) / 10 })
      if (outcome.timedOut) { result.status = 'FAIL'; result.note = 'timeout after ' + fmt(cfg.timeoutMs / 1000) + ' in ' + step.label; break }
      if (outcome.exitCode !== 0) { result.status = 'FAIL'; result.note = (outcome.signal ? 'killed by ' + outcome.signal : 'exit ' + outcome.exitCode) + ' in ' + step.label + (gate.steps().length > 1 ? ' (step ' + (result.steps.length) + ' of ' + gate.steps().length + '; later steps not run)' : ''); break }
    }
  } catch (error) {
    result.status = 'FAIL'
    result.note = 'runner error: ' + (error?.stack ?? error)
  }
  result.seconds = Math.round((Date.now() - started) / 100) / 10
  results.push(result)
  console.log(result.status.padEnd(5) + ' ' + fmt(result.seconds).padStart(8) + (result.note ? '  ' + result.note : ''))
  if (result.status === 'FAIL' && existsSync(log) && !result.note.startsWith('timeout')) console.log('\n' + tail(log).split('\n').map((l) => '    | ' + l).join('\n') + '\n')
}

// ---- summary ----------------------------------------------------------------------------

const failed = results.filter((r) => r.status === 'FAIL')
const skipped = results.filter((r) => r.status === 'SKIP')
const total = results.reduce((sum, r) => sum + r.seconds, 0)
const table = ['| Gate | Status | Seconds | Note |', '| --- | --- | --- | --- |', ...results.map((r) => '| ' + r.id + ' | ' + r.status + ' | ' + fmt(r.seconds) + ' | ' + (r.note || '') + ' |')].join('\n')
const summaryMd = '# verify-all ' + stamp(new Date()) + '\n\n' + selected.length + ' of ' + gates.length + ' gates, ' + failed.length + ' failed, ' + skipped.length + ' skipped, ' + fmt(total) + ' total (serial).\n\n' + table + '\n\n' + results.filter((r) => r.note).map((r) => '- ' + r.id + ' (' + r.status + '): ' + r.note).join('\n') + '\n'
writeFileSync(join(runDir, 'summary.md'), summaryMd)
writeFileSync(join(runDir, 'summary.json'), JSON.stringify({ finishedAt: new Date().toISOString(), cargoVia: cfg.cargoVia, gates: results, exitCode: failed.length ? 1 : 0 }, null, 2) + '\n')
console.log(table)
console.log('\n' + selected.length + ' gates: ' + (selected.length - failed.length - skipped.length) + ' passed, ' + failed.length + ' failed, ' + skipped.length + ' skipped; ' + fmt(total) + '; summary: ' + relative(repo, join(runDir, 'summary.md')))
for (const r of skipped) console.log('  skipped ' + r.id + ': ' + r.note)
process.exit(failed.length ? 1 : 0)
