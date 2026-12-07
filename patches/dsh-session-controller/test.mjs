import assert from 'node:assert/strict'
import { paginateModule, paginateBundle, paginateOld, DEFAULT_MAX_PAGE_BYTES, bytesOf, pageBytes, CLIENT_OPTIONS } from './impls.mjs'

assert.equal(DEFAULT_MAX_PAGE_BYTES, 1048576)
let checks = 0
const ok = (cond, label) => { checks++; if (!cond) throw new Error('FAIL: ' + label) }
const eq = (a, b, label) => { checks++; assert.deepStrictEqual(a, b, label) }

function msg(seq, role, text, extra) {
  return Object.assign({ seq, time: 1700000000000 + seq, type: role === 'user' ? 'user/message' : 'assistant/message', data: { text }, surfaceOp: 'append' }, extra)
}
function plain(seq, type, data) { return { seq, time: 1700000000000 + seq, type, data: data ?? {} } }
function buildLog(opts) {
  const turns = opts.turns, mpt = opts.msgsPerTurn, chars = opts.chars, cjk = opts.cjk === true, tools = opts.toolEvents ?? 0
  const ch = cjk ? '\u6c49' : 'a'
  const evs = []
  for (let t = 0; t < turns; t++) {
    evs.push(plain(evs.length, 'turn/start', { turn: t }))
    for (let m = 0; m < mpt; m++) {
      evs.push(msg(evs.length, m % 2 === 0 ? 'user' : 'assistant', ch.repeat(chars)))
      for (let k = 0; k < tools; k++) evs.push(plain(evs.length, 'tool/result', { text: ch.repeat(Math.floor(chars / 4)) }))
    }
    evs.push(plain(evs.length, 'turn/end', { turn: t }))
  }
  return evs
}
function groupLog() {
  return [
    plain(0, 'turn/start'),
    msg(1, 'user', 'a'.repeat(100)),
    msg(2, 'assistant', 'b'.repeat(600000)),
    msg(3, 'assistant', 'c'.repeat(600000), { sourceEventSeqs: [1] }),
    plain(4, 'turn/end'),
    plain(5, 'turn/start'),
    msg(6, 'user', 'd'.repeat(100), { sourceEventSeqs: [1, 2] }),
    msg(7, 'assistant', 'e'.repeat(100)),
  ]
}
function hugeLog() {
  return [plain(0, 'turn/start'), msg(1, 'user', 'x'.repeat(10)), msg(2, 'assistant', 'y'.repeat(3000000))]
}
function maxGroupBytes(evs) {
  let max = 0
  for (const e of evs) {
    let start = e.seq
    if ((e.type === 'user/message' || e.type === 'assistant/message') && e.surfaceOp === 'append' && e.sourceEventSeqs !== undefined) {
      for (const s of e.sourceEventSeqs) if (s < start) start = s
    }
    let b = 0
    for (let i = start; i <= e.seq; i++) b += bytesOf(evs[i])
    if (b > max) max = b
  }
  return max
}

const IMPLS = [['module', paginateModule], ['bundle', paginateBundle]]

// T1: with an infinite byte budget the new paginate must equal the old one exactly.
const smallLogs = [buildLog({ turns: 3, msgsPerTurn: 4, chars: 20 }), buildLog({ turns: 3, msgsPerTurn: 4, chars: 20, cjk: true }), buildLog({ turns: 2, msgsPerTurn: 3, chars: 50, toolEvents: 2 }), groupLog(), []]
let t1 = 0
for (const evs of smallLogs) {
  const len = evs.length
  const befores = [undefined, 1, 4, 7, Math.max(0, len - 1), len]
  const throughs = [len - 1, Math.min(3, len - 1), -1]
  for (const mm of [1, 2, 3, 7, 50, 500]) {
    for (const tw of [undefined, { minMessages: 1, minTurns: 1 }, { minMessages: 50, minTurns: 2 }]) {
      for (const before of befores) {
        for (const through of throughs) {
          const old = paginateOld(evs, before, mm, through, tw)
          for (const [name, impl] of IMPLS) {
            eq(impl(evs, before, mm, through, tw, Infinity), old, 'T1 infinite-budget equivalence ' + name)
            if (pageBytes(evs) <= DEFAULT_MAX_PAGE_BYTES) eq(impl(evs, before, mm, through, tw), old, 'T1 default-budget no-op on small log ' + name)
          }
          t1++
        }
      }
    }
  }
}
console.log('T1 equivalence combinations:', t1)

for (const [name, impl] of IMPLS) {
  // T2: byte cap stops the scan on a big log; the crossing event stays in the page.
  const big = buildLog({ turns: 30, msgsPerTurn: 4, chars: 60000 })
  const last = big.length - 1
  const maxEvent = Math.max(...big.map(bytesOf))
  const p = impl(big, undefined, 500, last, CLIENT_OPTIONS.turnWindow)
  const pb = pageBytes(p.events)
  ok(p.events.length > 0, 'T2 non-empty ' + name)
  ok(p.hasMore === true, 'T2 hasMore ' + name)
  ok(pb > DEFAULT_MAX_PAGE_BYTES, 'T2 budget used ' + name)
  ok(pb <= DEFAULT_MAX_PAGE_BYTES + maxEvent, 'T2 bound ' + name + ' pb=' + pb)
  ok(p.events[p.events.length - 1].seq === last, 'T2 newest kept ' + name)
  const p2 = impl(big, undefined, 500, last, CLIENT_OPTIONS.turnWindow, 200000)
  ok(pageBytes(p2.events) <= 200000 + maxEvent && pageBytes(p2.events) > 200000, 'T2 explicit budget ' + name)
  console.log('T2 ' + name + ': first page', p.events.length, 'events,', (pb / 1048576).toFixed(2), 'MiB (old would be', (pageBytes(paginateOld(big, undefined, 500, last, CLIENT_OPTIONS.turnWindow).events) / 1048576).toFixed(2), 'MiB)')

  // T3: one oversized event still travels whole and pagination progresses.
  const huge = hugeLog()
  const h1 = impl(huge, undefined, 500, 2, CLIENT_OPTIONS.turnWindow)
  eq(h1.events.map(e => e.seq), [2], 'T3 huge alone ' + name)
  ok(h1.hasMore === true, 'T3 hasMore ' + name)
  const h2 = impl(huge, 2, 500, 2, CLIENT_OPTIONS.turnWindow)
  eq(h2.events.map(e => e.seq), [0, 1], 'T3 older page ' + name)
  ok(h2.hasMore === false, 'T3 exhausted ' + name)

  // T4: the crossing message keeps its source group whole (maxMessages rule).
  const gl = groupLog()
  const g1 = impl(gl, undefined, 500, 7, undefined, 500000)
  eq(g1.events[0].seq, 1, 'T4 group pulled in ' + name)
  const g2 = impl(gl, undefined, 500, 7, undefined, 1048576)
  ok(g2.events[0].seq >= 2, 'T4 later cut without group ' + name)

  // T5: budget counts UTF-8 bytes, not UTF-16 units.
  const cjk = buildLog({ turns: 1, msgsPerTurn: 30, chars: 40000, cjk: true })
  let total = 0, expected = 0
  for (let i = cjk.length - 1; i >= 0; i--) { total += bytesOf(cjk[i]); expected++; if (total > DEFAULT_MAX_PAGE_BYTES) break }
  const c1 = impl(cjk, undefined, 500, cjk.length - 1, undefined)
  eq(c1.events.length, expected, 'T5 byte-based count ' + name)
  ok(pageBytes(c1.events) <= DEFAULT_MAX_PAGE_BYTES + bytesOf(cjk[cjk.length - expected]), 'T5 bound ' + name)

  // T6: full backwards walk reconstructs the log exactly, every page bounded.
  const walkLogs = [big, buildLog({ turns: 10, msgsPerTurn: 6, chars: 30000, cjk: true }), buildLog({ turns: 5, msgsPerTurn: 4, chars: 1000, toolEvents: 3 }), gl, huge]
  for (const evs of walkLogs) {
    const bound = DEFAULT_MAX_PAGE_BYTES + maxGroupBytes(evs)
    for (const tw of [CLIENT_OPTIONS.turnWindow, { minMessages: 1, minTurns: 1 }, undefined]) {
      const pages = []
      let before, guard = 0
      for (;;) {
        const p = impl(evs, before, 500, evs.length - 1, tw)
        ok(p.events.length > 0, 'T6 non-empty page ' + name)
        ok(pageBytes(p.events) <= bound, 'T6 page bound ' + name)
        pages.push(p.events)
        if (!p.hasMore) break
        before = p.events[0].seq
        ok(before > 0, 'T6 progress ' + name)
        if (++guard > evs.length + 5) throw new Error('T6 no termination ' + name)
      }
      const rebuilt = pages.reverse().flat()
      eq(rebuilt, evs, 'T6 coverage ' + name)
    }
  }

  // T7: throughSeq and beforeSeq window the scan.
  const wl = buildLog({ turns: 4, msgsPerTurn: 4, chars: 30 })
  const w1 = impl(wl, 5, 500, 9, undefined, 1000)
  ok(w1.events.every(e => e.seq < 5), 'T7 beforeSeq wins ' + name)
  const w2 = impl(wl, undefined, 500, 3, undefined)
  ok(w2.events.every(e => e.seq <= 3), 'T7 throughSeq ' + name)

  // T8: empty windows.
  eq(impl([], undefined, 50, -1), { events: [], hasMore: false }, 'T8 empty log ' + name)
  eq(impl(wl, undefined, 50, -1), { events: [], hasMore: false }, 'T8 throughSeq -1 ' + name)
  eq(impl(wl, 0, 50, 9), { events: [], hasMore: false }, 'T8 beforeSeq 0 ' + name)

  // T9: turn window and message budget still win when they hit before the byte budget.
  const small = buildLog({ turns: 3, msgsPerTurn: 4, chars: 10 })
  eq(impl(small, undefined, 500, small.length - 1, { minMessages: 1, minTurns: 1 }), paginateOld(small, undefined, 500, small.length - 1, { minMessages: 1, minTurns: 1 }), 'T9 turnWindow wins ' + name)
  eq(impl(small, undefined, 3, small.length - 1, undefined), paginateOld(small, undefined, 3, small.length - 1, undefined), 'T9 maxMessages wins ' + name)
}

// T10: module and bundle agree on the big cases.
const big = buildLog({ turns: 30, msgsPerTurn: 4, chars: 60000 })
eq(paginateModule(big, undefined, 500, big.length - 1, CLIENT_OPTIONS.turnWindow), paginateBundle(big, undefined, 500, big.length - 1, CLIENT_OPTIONS.turnWindow), 'T10 module==bundle')

console.log('ALL PASS:', checks, 'checks')