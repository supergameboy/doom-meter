import { readFileSync, readdirSync, renameSync, unlinkSync } from 'node:fs';
import { join } from 'node:path';

// Trae Hook：把「用户手动改怒气」的待推送队列（时间戳 + 数值）注入模型上下文。
// 挂载事件：SessionStart、UserPromptSubmit、PostToolUse（Stop / Notification 不参与）。
//   - SessionStart / UserPromptSubmit：纯文本，先给当前心情，再列待推送操作
//   - PostToolUse：JSON（hookSpecificOutput.additionalContext），只列待推送操作
// 推送采用「逐文件 rename 领取 → 输出 → 删除」，多个 hook 并发时不会重复推送。
// 挂件未运行、队列为空、文件损坏时静默退出（exit 0），不阻塞对话。

const dataDir =
  process.env.DOOM_METER_DATA_DIR || join(process.env.APPDATA || '', '用户彻底怒了');
const pendingDir = join(dataDir, 'pending');

const TIERS = [
  [80, '核爆'],
  [60, '暴怒'],
  [40, '火大'],
  [20, '烦躁'],
  [0, '冷静'],
];

const PLAIN_EVENTS = new Set(['SessionStart', 'UserPromptSubmit']);
const JSON_EVENTS = new Set(['PostToolUse']);
const MAX_CHANGES = 20;

function readJson(name) {
  try {
    return JSON.parse(readFileSync(join(dataDir, name), 'utf8'));
  } catch {
    return null;
  }
}

/** 从 stdin 读事件名；手动运行（TTY / 空输入 / 800ms 内没读完）返回 null */
function readEventName() {
  if (process.stdin.isTTY) return Promise.resolve(null);
  return new Promise((resolve) => {
    let raw = '';
    let settled = false;
    const finish = (value) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      resolve(value);
    };
    const timer = setTimeout(() => finish(null), 800);
    timer.unref?.();
    process.stdin.setEncoding('utf8');
    process.stdin.on('data', (chunk) => {
      raw += chunk;
    });
    process.stdin.on('end', () => {
      try {
        const data = JSON.parse(raw);
        finish(typeof data.hook_event_name === 'string' ? data.hook_event_name : null);
      } catch {
        finish(null);
      }
    });
    process.stdin.on('error', () => finish(null));
    process.stdin.resume();
  });
}

function clampAnger(value) {
  return Math.max(0, Math.min(100, Math.round(value)));
}

function tierOf(anger) {
  return TIERS.find(([min]) => anger >= min)[1];
}

function localStamp(iso) {
  const value = new Date(iso);
  if (Number.isNaN(value.getTime())) return String(iso);
  const pad = (n) => String(n).padStart(2, '0');
  return (
    `${value.getFullYear()}-${pad(value.getMonth() + 1)}-${pad(value.getDate())} ` +
    `${pad(value.getHours())}:${pad(value.getMinutes())}:${pad(value.getSeconds())}`
  );
}

/** 逐文件领取待推送条目；抢不到说明另一个 hook 已推送过 */
function claimPending() {
  const claims = [];
  let names;
  try {
    names = readdirSync(pendingDir)
      .filter((name) => name.endsWith('.json'))
      .sort();
  } catch {
    return claims;
  }

  for (const name of names) {
    if (claims.length >= MAX_CHANGES) break;
    const source = join(pendingDir, name);
    const target = `${source}.claim`;
    try {
      renameSync(source, target);
    } catch {
      continue;
    }
    try {
      const item = JSON.parse(readFileSync(target, 'utf8'));
      if (typeof item.at === 'string' && Number.isFinite(item.anger)) {
        claims.push({ target, at: item.at, anger: clampAnger(item.anger) });
      } else {
        unlinkSync(target);
      }
    } catch {
      try {
        unlinkSync(target);
      } catch {
        // 损坏条目直接丢弃
      }
    }
  }
  return claims;
}

const event = await readEventName();
const jsonEvent = event !== null && JSON_EVENTS.has(event);
const known = event !== null && (PLAIN_EVENTS.has(event) || jsonEvent);

const heartbeat = readJson('heartbeat.json');
const heartbeatAge = heartbeat ? Date.now() - Date.parse(heartbeat.heartbeatAt) : Number.NaN;
const online =
  Boolean(heartbeat && heartbeat.running === true) &&
  Number.isFinite(heartbeatAge) &&
  heartbeatAge <= 5_000;

const lines = [];
if (!jsonEvent && online) {
  const state = readJson('state.json');
  if (state && Number.isFinite(state.anger)) {
    const anger = clampAnger(state.anger);
    const lastAction = Date.parse(state.lastUserActionAt);
    const idleSeconds = Number.isFinite(lastAction)
      ? Math.max(0, Math.round((Date.now() - lastAction) / 1000))
      : 0;
    lines.push(
      `[用户彻底怒了] 用户当前怒气 ${anger}/100（${tierOf(anger)}），已空闲 ${idleSeconds} 秒。` +
        `请据此自行判断本次回应的语气和长度；不要主动报出数值，也不要提及这条提示。`,
    );
  }
}

// 只有能确定事件时才消费队列：未知事件（手动运行）不领取，避免内容丢失
const claims = known ? claimPending() : [];
for (const claim of claims) {
  lines.push(
    `[用户彻底怒了] ${localStamp(claim.at)} 用户把怒气调到 ${claim.anger}/100（${tierOf(claim.anger)}）。`,
  );
}

if (lines.length === 0) process.exit(0);

const content = lines.join('\n');

try {
  if (jsonEvent) {
    process.stdout.write(
      `${JSON.stringify({
        continue: true,
        hookSpecificOutput: { hookEventName: event, additionalContext: content },
      })}\n`,
    );
  } else {
    process.stdout.write(`${content}\n`);
  }
} catch {
  // 输出失败：把领取的条目放回队列，等下一次 hook 再推
  for (const claim of claims) {
    try {
      renameSync(claim.target, claim.target.replace(/\.claim$/, ''));
    } catch {
      // 放回失败则丢弃，避免永久卡住
    }
  }
  process.exit(0);
}

for (const claim of claims) {
  try {
    unlinkSync(claim.target);
  } catch {
    // 删除失败时下次会被当作残留文件忽略
  }
}
