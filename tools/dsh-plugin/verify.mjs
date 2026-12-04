import assert from 'node:assert/strict'
import { mkdirSync, mkdtempSync, readdirSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { apply } from './index.js'

const dataDir = mkdtempSync(join(tmpdir(), 'doom-meter-dsh-'))
const pendingDir = join(dataDir, 'pending')
mkdirSync(pendingDir, { recursive: true })

function writeState(anger, running) {
  writeFileSync(
    join(dataDir, 'heartbeat.json'),
    JSON.stringify({ schemaVersion: 1, heartbeatAt: new Date().toISOString(), running }),
  )
  writeFileSync(
    join(dataDir, 'state.json'),
    JSON.stringify({ anger, lastUserActionAt: new Date().toISOString() }),
  )
}

function writePending(name, at, anger) {
  writeFileSync(
    join(pendingDir, name),
    JSON.stringify({ schemaVersion: 1, at, anger, source: 'click' }),
  )
}

const handlers = {}
const ctx = { on(event, handler) { handlers[event] = handler } }
await apply(ctx, { dataDir })

const next = async () => ({ kind: 'enter', messages: [] })
const payload = (turn) => ({ agent: { id: 'agent-1' }, turn })

writeState(42, true)
let decision = await handlers['agent/pre-step'](payload(1), next)
assert.equal(decision.messages.length, 1)
assert.match(decision.messages[0].content[0].text, /用户当前怒气 42\/100/)
assert.equal(decision.messages[0].source.kind, 'doom-meter')

decision = await handlers['agent/pre-step'](payload(1), next)
assert.equal(decision.messages.length, 0, '同一 turn 不重复注入')

writePending('1796240000000-1-1.json', new Date().toISOString(), 55)
decision = await handlers['agent/pre-step'](payload(1), next)
assert.equal(decision.messages.length, 1)
assert.match(decision.messages[0].content[0].text, /用户把怒气调到 55\/100/)
assert.equal(readdirSync(pendingDir).length, 0, '推送后队列清空')

writeState(42, false)
decision = await handlers['agent/pre-step'](payload(2), next)
assert.equal(decision.messages.length, 0, '离线不注入心情')

writePending('1796240001000-1-2.json', new Date().toISOString(), 70)
decision = await handlers['agent/pre-step'](payload(2), next)
assert.equal(decision.messages.length, 1)
assert.match(decision.messages[0].content[0].text, /70\/100/)

const hold = async () => ({ kind: 'hold' })
decision = await handlers['agent/pre-step'](payload(3), hold)
assert.equal(decision.kind, 'hold')

assert.ok(readdirSync(join(dataDir, 'plugin')).includes('loaded.json'), '写入加载标记')

console.log('verify ok')
