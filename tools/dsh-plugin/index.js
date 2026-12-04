/**
 * DeepSeek Harness（dsh）原生插件：把「用户彻底怒了」的怒气状态带进模型上下文。
 *
 * 走 dsh 自己的 `agent/pre-step` 瀑布：取到循环本来的决策后，在 messages 末尾追加
 * 一条带 `source.kind` 的 user 消息，内容随会话日志一起提交，可回放、续会话、压缩。
 *
 * 行为：
 *   - 每个 turn 的第一步：注入当前怒气（挂件在线时）。
 *   - 任意一步：若 `%APPDATA%\用户彻底怒了\pending\` 有待推送的用户操作，逐条注入
 *     「本地时间 + 怒气值」，随后删除这些文件（推送即清空）。
 *
 * 任何异常都原样返回循环的决策，插件问题不会拖垮一轮。
 */

import { randomUUID } from 'node:crypto'
import {
  mkdirSync,
  readFileSync,
  readdirSync,
  renameSync,
  unlinkSync,
  writeFileSync,
} from 'node:fs'
import { join } from 'node:path'

/** Cordis 插件名，与 package.json 的 name 一致。 */
export const name = 'doom-meter-dsh'

/** 本插件不依赖其它服务，按需直接读本地文件。 */
export const inject = []

/** 注入消息的来源标记，便于与真实用户消息区分。 */
const SOURCE_KIND = 'doom-meter'

const PLUGIN_VERSION = '0.1.0'

const TIERS = [
  [80, '核爆'],
  [60, '暴怒'],
  [40, '火大'],
  [20, '烦躁'],
  [0, '冷静'],
]

const DEFAULT_MAX_CHANGES = 20

/**
 * 数据目录：配置 > 环境变量 > `%APPDATA%\用户彻底怒了`。
 * @param {{dataDir?: string} | undefined} config
 * @returns {string | undefined}
 */
function resolveDataDir(config) {
  const configured = typeof config?.dataDir === 'string' ? config.dataDir.trim() : ''
  if (configured !== '') return configured
  const override = typeof process.env.DOOM_METER_DATA_DIR === 'string'
    ? process.env.DOOM_METER_DATA_DIR.trim()
    : ''
  if (override !== '') return override
  const appdata = typeof process.env.APPDATA === 'string' ? process.env.APPDATA : ''
  return appdata === '' ? undefined : join(appdata, '用户彻底怒了')
}

/** @param {string} file */
function readJson(file) {
  try {
    return JSON.parse(readFileSync(file, 'utf8'))
  } catch {
    return undefined
  }
}

/** @param {number} value */
function clampAnger(value) {
  return Math.max(0, Math.min(100, Math.round(value)))
}

/** @param {number} anger */
function tierOf(anger) {
  return TIERS.find(([min]) => anger >= min)[1]
}

/** ISO 时间转本地 `YYYY-MM-DD HH:mm:ss`。 @param {string} iso */
function localStamp(iso) {
  const value = new Date(iso)
  if (Number.isNaN(value.getTime())) return String(iso)
  const pad = (part) => String(part).padStart(2, '0')
  return (
    `${value.getFullYear()}-${pad(value.getMonth() + 1)}-${pad(value.getDate())} ` +
    `${pad(value.getHours())}:${pad(value.getMinutes())}:${pad(value.getSeconds())}`
  )
}

/**
 * 挂件是否在线：心跳 5 秒内且 running 为 true。
 * @param {string} dataDir
 */
function isOnline(dataDir) {
  const heartbeat = readJson(join(dataDir, 'heartbeat.json'))
  if (heartbeat === undefined || heartbeat.running !== true) return false
  const age = Date.now() - Date.parse(heartbeat.heartbeatAt)
  return Number.isFinite(age) && age <= 5_000
}

/**
 * 当前怒气提示行；离线返回 undefined。
 * @param {string} dataDir
 * @returns {string | undefined}
 */
function moodLine(dataDir) {
  if (!isOnline(dataDir)) return undefined
  const state = readJson(join(dataDir, 'state.json'))
  if (state === undefined || !Number.isFinite(state.anger)) return undefined
  const anger = clampAnger(state.anger)
  const lastAction = Date.parse(state.lastUserActionAt)
  const idleSeconds = Number.isFinite(lastAction)
    ? Math.max(0, Math.round((Date.now() - lastAction) / 1000))
    : 0
  return (
    `[用户彻底怒了] 用户当前怒气 ${anger}/100（${tierOf(anger)}），已空闲 ${idleSeconds} 秒。` +
    '请据此自行判断本次回应的语气和长度；不要主动报出数值，也不要提及这条提示。'
  )
}

/**
 * 逐文件 rename 领取待推送条目，抢不到说明已被其它消费者（如 Trae hook）推走。
 * @param {string} dataDir
 * @param {number} limit
 * @returns {{target: string, at: string, anger: number}[]}
 */
function claimPending(dataDir, limit) {
  const pendingDir = join(dataDir, 'pending')
  let names
  try {
    names = readdirSync(pendingDir).filter((entry) => entry.endsWith('.json')).sort()
  } catch {
    return []
  }

  const claims = []
  for (const entry of names) {
    if (claims.length >= limit) break
    const source = join(pendingDir, entry)
    const target = `${source}.claim`
    try {
      renameSync(source, target)
    } catch {
      continue
    }
    try {
      const item = JSON.parse(readFileSync(target, 'utf8'))
      if (typeof item.at === 'string' && Number.isFinite(item.anger)) {
        claims.push({ target, at: item.at, anger: clampAnger(item.anger) })
        continue
      }
    } catch {
      // 损坏条目直接丢弃
    }
    try {
      unlinkSync(target)
    } catch {
      // 删除失败时留作残留文件，不影响本轮
    }
  }
  return claims
}

/** @param {{at: string, anger: number}} claim */
function changeLine(claim) {
  return `[用户彻底怒了] ${localStamp(claim.at)} 用户把怒气调到 ${claim.anger}/100（${tierOf(claim.anger)}）。`
}

/**
 * 与循环发布消息的形态保持一致：冻结整棵对象。
 * @template T
 * @param {T} value
 * @returns {T}
 */
function deepFreeze(value) {
  if (value === null || typeof value !== 'object' || Object.isFrozen(value)) return value
  Object.freeze(value)
  for (const key of Object.keys(value)) deepFreeze(value[key])
  return value
}

/** @param {string} text */
function createInjectedMessage(text) {
  return deepFreeze({
    id: randomUUID(),
    role: 'user',
    content: [{ type: 'text', text }],
    source: { kind: SOURCE_KIND },
  })
}

/** 记录一次插件加载，供安装器与 `status` 判断插件是否真的被 dsh 载入。 @param {string} dataDir */
function markLoaded(dataDir) {
  try {
    const dir = join(dataDir, 'plugin')
    mkdirSync(dir, { recursive: true })
    writeFileSync(
      join(dir, 'loaded.json'),
      JSON.stringify(
        { plugin: name, version: PLUGIN_VERSION, at: new Date().toISOString(), pid: process.pid },
        null,
        2,
      ),
      'utf8',
    )
  } catch {
    // 写标记失败不影响注入
  }
}

/**
 * @param {import('@deepseek-ai/cordis').Context} ctx
 * @param {{dataDir?: string, injectMoodEachTurn?: boolean, maxChanges?: number} | undefined} config
 */
export async function apply(ctx, config) {
  const dataDir = resolveDataDir(config)
  const injectMood = config?.injectMoodEachTurn !== false
  const limit =
    Number.isSafeInteger(config?.maxChanges) && config.maxChanges > 0
      ? config.maxChanges
      : DEFAULT_MAX_CHANGES
  const lastTurnByAgent = new Map()

  if (dataDir !== undefined) markLoaded(dataDir)

  ctx.on('agent/pre-step', async (payload, next) => {
    const decision = await next()
    try {
      if (decision.kind !== 'enter' || dataDir === undefined) return decision

      const agentId = payload?.agent?.id ?? 'default'
      const isNewTurn = lastTurnByAgent.get(agentId) !== payload?.turn
      const lines = []

      if (isNewTurn && injectMood) {
        const mood = moodLine(dataDir)
        if (mood !== undefined) lines.push(mood)
      }

      const claims = claimPending(dataDir, limit)
      for (const claim of claims) lines.push(changeLine(claim))

      lastTurnByAgent.set(agentId, payload?.turn)
      if (lines.length === 0) return decision

      // 内容已进入本轮决策，队列随即清空
      for (const claim of claims) {
        try {
          unlinkSync(claim.target)
        } catch {
          // 残留文件下次会被当作损坏条目丢弃
        }
      }

      return { ...decision, messages: [...decision.messages, createInjectedMessage(lines.join('\n'))] }
    } catch {
      return decision
    }
  })
}
