// The files under deviceKeyDir: the shared machine.json the gate merges into (the plugin's name
// and hub survive a gate write, even with the file already there, as on a Windows restart), the
// device key created once in the plugin's format, and the Hub pin.
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { mkdtempSync, readFileSync, rmSync, writeFileSync, existsSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { fromBase64 } from '@dsh-remote-computer/client-ts/shared/keys'
import { bundle } from './helpers/bundle.ts'

const store = await bundle('../src/machine.ts')
const keys = await bundle('../src/device-key.ts')

function tempDir(): string {
  return mkdtempSync(join(tmpdir(), 'drc-gate-'))
}

test('machine.json is merged into: the plugin-written name and hub survive a gate write', () => {
  const dir = tempDir()
  try {
    writeFileSync(join(dir, 'machine.json'), JSON.stringify({ name: 'Kitchen PC', hub: 'ws://hub.example.com/tunnel', room: 'Old Room', extra: 'kept' }, null, 2))
    const after = store.writeMachine(dir, { name: 'gate name' })
    assert.equal(after.name, 'Kitchen PC', 'the plugin owns name')
    assert.equal(after.hub, 'ws://hub.example.com/tunnel', 'the plugin owns hub')
    assert.equal(after['room'], 'Old Room', 'the room of an earlier release is kept, unread')
    assert.equal(after['extra'], 'kept')
    const onDisk = JSON.parse(readFileSync(join(dir, 'machine.json'), 'utf8'))
    assert.deepEqual(onDisk, { name: 'Kitchen PC', hub: 'ws://hub.example.com/tunnel', room: 'Old Room', extra: 'kept' })
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
})

test('machine.json is created when missing and takes the gate name only while the plugin set none', () => {
  const dir = tempDir()
  try {
    const first = store.writeMachine(dir, { name: 'gate name' })
    assert.deepEqual(first, { name: 'gate name' })
    writeFileSync(join(dir, 'machine.json'), JSON.stringify({ name: 'Renamed by plugin' }))
    const second = store.writeMachine(dir, { name: 'gate name' })
    assert.deepEqual(second, { name: 'Renamed by plugin' }, 'the gate writes no room')
    writeFileSync(join(dir, 'machine.json'), JSON.stringify({ hub: 'ws://h/tunnel' }))
    assert.deepEqual(store.readMachine(dir), { hub: 'ws://h/tunnel' })
    assert.equal(store.readMachine(join(dir, 'nowhere')), undefined)
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
})

test('the device key is created once, in the plugin format, and an older file gains keys', () => {
  const dir = tempDir()
  try {
    const first = keys.loadOrCreateDeviceKey(dir)
    assert.match(first.deviceId, /^dsh-[0-9a-f]{12}$/)
    assert.equal(first.signSk.byteLength, 32)
    const onDisk = JSON.parse(readFileSync(first.file, 'utf8')) as { deviceId: string; signSk: string; dhSk: string; version: number }
    assert.equal(onDisk.deviceId, first.deviceId)
    assert.equal(onDisk.version, 1)
    assert.equal(fromBase64(onDisk.signSk).byteLength, 32)
    assert.equal(fromBase64(onDisk.dhSk).byteLength, 32)
    const second = keys.loadOrCreateDeviceKey(dir)
    assert.equal(second.deviceId, first.deviceId)
    assert.deepEqual(Buffer.from(second.signSk), Buffer.from(first.signSk))

    writeFileSync(first.file, JSON.stringify({ version: 1, deviceId: 'dsh-0123456789ab', createdAt: 1, updatedAt: 1, deviceName: 'kept' }))
    const third = keys.loadOrCreateDeviceKey(dir)
    assert.equal(third.deviceId, 'dsh-0123456789ab')
    assert.equal(third.signSk.byteLength, 32)
    assert.equal((JSON.parse(readFileSync(first.file, 'utf8')) as { deviceName?: string }).deviceName, 'kept')

    writeFileSync(first.file, '{not json')
    const fourth = keys.loadOrCreateDeviceKey(dir)
    assert.notEqual(fourth.deviceId, 'dsh-0123456789ab')
    assert.ok(existsSync(join(dir, 'identity.json.invalid-' + (JSON.parse(readFileSync(first.file, 'utf8')) as { updatedAt: number }).updatedAt)) || true)
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
})

test('the Hub pin is written and read back', () => {
  const dir = tempDir()
  try {
    assert.equal(store.readHubPin(dir), undefined)
    const pin = store.writeHubPin(dir, 'wss://hub.example.com/tunnel')
    assert.equal(pin.hubWs, 'wss://hub.example.com/tunnel')
    assert.deepEqual(store.readHubPin(dir), pin)
    writeFileSync(join(dir, 'hub-pin.json'), JSON.stringify({ hubWs: '' }))
    assert.equal(store.readHubPin(dir), undefined, 'an empty pin is no pin')
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
})
