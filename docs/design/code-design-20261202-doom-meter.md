# 代码设计 - 用户彻底怒了（DOOM METER）

## 文档信息
| 项目 | 内容 |
|------|------|
| 文档版本 | v1.1.0 |
| 创建日期 | 2026-12-02 20:19:15 |
| 最后更新 | 2026-12-02 20:26:00 |
| 设计类型 | 代码设计（S4） |
| 上游输入 | [系统设计](system-design-20261202-doom-meter.md)（G4-T）、[交互](interaction-design-20261202-doom-meter.md)（G4-X1）、[UI](ui-design-20261202-doom-meter.md)（G4-X2）、[功能](feature-design-20261202-doom-meter.md)（G2） |
| 前置门禁 | G5 全局定稿已批准（2026-12-02 20:19:15） |
| 状态 | 草稿 → 待验证 → 待 G6 定稿 |

---

## 1. 代码设计背景

### 1.1 设计目标
把系统设计的 6 个子系统、14 个模块落成可直接编码的 TypeScript 结构：文件、类、方法签名、类型、关键算法与错误处理，做到实现阶段不需要再做结构决策。

### 1.2 设计约束
| 类型 | 内容 |
|------|------|
| 语言 | TypeScript 5.x，`strict: true`，禁止 `any` |
| 运行时 | Electron 43（主进程/渲染）、Node 24（边车） |
| 构建 | Vite；四入口：main / preload / renderer / mcp |
| 范式 | 类 + 纯函数混合：状态与生命周期用类，规则计算用纯函数 |
| 依赖 | Electron 内置、MCP SDK 1.32.2、zod（SDK 依赖）；不引入 UI 框架 |
| 命名 | 类 PascalCase、方法与变量 camelCase、常量 UPPER_SNAKE、文件 kebab-case |
| 平台 | Windows 10/11；不写平台分支以外的兼容层 |

### 1.3 质量目标
| 维度 | 目标 |
|------|------|
| 可读性 | 单文件 ≤300 行；单方法 ≤40 行；命名即语义 |
| 可维护性 | 规则计算纯函数化；IO 与业务分离；错误码集中 |
| 可测试性 | 时钟、路径、随机源可注入；核心算法无 Electron 依赖 |
| 性能 | 主进程单次变更 ≤1ms；渲染 60fps；状态落盘 ≤10ms 合并 |

---

## 2. L0 决策记录表

| 序号 | 时间戳 | 决策点 | 方案A | 方案B | 方案C | 用户选择 | 选择理由 |
|------|--------|--------|-------|-------|-------|----------|----------|
| CD-01 | 2026-12-02 20:19:15 | 代码组织 | 按进程分目录（main/preload/renderer/mcp/shared） | 按功能域分目录 | 按层分目录（controller/service/repo） | 方案A（Agent 决策） | 与系统设计的进程边界一一对应，构建入口清晰 |
| CD-02 | 2026-12-02 20:19:15 | 状态管理 | 单例 MoodStore + 订阅 | 事件总线 | 外部状态库 | 方案A（Agent 决策） | 单写者模型最简，依赖最少，易测试 |
| CD-03 | 2026-12-02 20:19:15 | UI 技术 | 原生 DOM + Canvas | React | Web Components | 方案A（Agent 决策） | 单窗口、组件少，框架收益低于运行成本 |
| CD-04 | 2026-12-02 20:19:15 | 规则计算 | 纯函数模块（tier/decay/trend/slider-math） | 类方法 | 内联在调用处 | 方案A（Agent 决策） | 可单测、无副作用、边界清晰 |
| CD-05 | 2026-12-02 20:19:15 | 错误表达 | 集中 ErrorCode + AppError | 分散字符串 | Result 类型全链路 | 方案A（Agent 决策） | 与系统 15 个错误码直接对应，改动面小 |

---

## 3. 代码组织

### 3.1 命名规范

| 类型 | 规范 | 示例 |
|------|------|------|
| 类 | PascalCase | `MoodStore`、`StateBridge` |
| 接口/类型 | PascalCase | `MoodSnapshot`、`DecayMode` |
| 方法/函数 | camelCase | `applyChange`、`tierOf` |
| 常量 | UPPER_SNAKE | `MAX_HISTORY`、`DECAY_FACTOR` |
| 文件名 | kebab-case | `mood-store.ts`、`face-renderer.ts` |
| IPC 通道 | `domain:action` | `mood:set`、`window:drag-by` |
| 私有字段 | `#` 或 `private` | `private timer` |

### 3.2 目录结构

```text
littlething/
├── package.json
├── tsconfig.json
├── tsconfig.main.json
├── tsconfig.renderer.json
├── vite.config.ts
├── src/
│   ├── shared/
│   │   ├── types.ts              # 全部跨进程类型
│   │   ├── constants.ts          # 阈值、档位、错误码、通道名
│   │   ├── errors.ts             # AppError 与错误构造
│   │   ├── tier.ts               # 档位纯函数
│   │   ├── decay.ts              # 衰减纯函数
│   │   ├── trend.ts              # 趋势纯函数
│   │   ├── slider-math.ts        # 滑条映射纯函数
│   │   └── time.ts               # 时钟接口与实现
│   ├── main/
│   │   ├── index.ts              # 启动编排
│   │   ├── app-context.ts        # 依赖组装
│   │   ├── ipc-router.ts         # IPC 白名单处理
│   │   ├── window-shell.ts       # 挂件窗口 + 设置窗口
│   │   ├── tray-controller.ts    # 托盘菜单与图标
│   │   ├── hotkey-controller.ts  # 快捷键注册/挂起
│   │   ├── single-instance.ts    # 单实例锁
│   │   ├── error-router.ts       # 错误到通道 + 去重
│   │   ├── mood/
│   │   │   ├── mood-store.ts     # 唯一状态源
│   │   │   ├── decay-scheduler.ts# 60s tick 源
│   │   │   └── history-buffer.ts # 环形缓冲
│   │   └── infra/
│   │       ├── config-store.ts   # config.json
│   │       ├── state-bridge.ts   # state.json + heartbeat.json 写
│   │       ├── state-reader.ts   # state.json 启动读取
│   │       ├── atomic-json.ts    # 原子读写
│   │       └── logger.ts         # 文件日志
│   ├── preload/
│   │   ├── main-preload.ts       # DoomMeterApi
│   │   └── settings-preload.ts   # HotkeySettingsApi
│   ├── renderer/
│   │   ├── index.html
│   │   ├── main.ts               # 渲染入口
│   │   ├── input-router.ts       # 滑条/滚轮/键盘/点击/握条
│   │   ├── face/
│   │   │   ├── face-renderer.ts  # Canvas 绘制与动画
│   │   │   ├── face-data.ts      # 32×32 表情参数表
│   │   │   └── palettes.ts       # 8 色调色板
│   │   ├── ui/
│   │   │   ├── slider.ts         # 竖向滑条
│   │   │   ├── hover-bar.ts      # 底栏
│   │   │   ├── toast.ts          # 提示条
│   │   │   └── drag-grip.ts      # 握条
│   │   └── styles.css
│   ├── settings/
│   │   ├── index.html
│   │   ├── settings.ts           # 快捷键设置面板
│   │   └── settings.css
│   └── mcp/
│       ├── server.ts             # stdio 入口
│       ├── tools.ts              # 三工具注册
│       ├── wait-hub.ts           # 等待与超时
│       ├── state-reader.ts       # 状态/心跳读取
│       └── wire.ts               # camelCase → snake_case
├── tests/
│   ├── unit/
│   │   ├── tier.test.ts
│   │   ├── decay.test.ts
│   │   ├── trend.test.ts
│   │   ├── slider-math.test.ts
│   │   ├── history-buffer.test.ts
│   │   ├── atomic-json.test.ts
│   │   └── wait-hub.test.ts
│   └── integration/
│       └── mcp-tools.test.ts
└── dist/
    ├── main/
    ├── preload/
    ├── renderer/
    └── mcp/server.js
```

### 3.3 模块依赖

```mermaid
graph TB
    subgraph Shared["shared（无副作用）"]
        T[types / constants]
        R[tier / decay / trend / slider-math]
        K[time]
    end
    subgraph Main["main"]
        MS[mood-store]
        DS[decay-scheduler]
        HB[history-buffer]
        WS[window-shell]
        CFG[config-store]
        BR[state-bridge]
        TR[tray-controller]
        HK[hotkey-controller]
        SI[single-instance]
        ER[error-router]
        IPC[ipc-router]
    end
    subgraph Preload["preload"]
        P1[main-preload]
        P2[settings-preload]
    end
    subgraph Renderer["renderer / settings"]
        RD[face / slider / hover / input]
        ST[settings]
    end
    subgraph Mcp["mcp"]
        SV[server]
        TL[tools]
        WH[wait-hub]
        SR[state-reader]
    end

    MS --> R
    DS --> MS
    DS --> CFG
    HB --> T
    WS --> CFG
    BR --> T
    TR --> MS
    TR --> CFG
    HK --> CFG
    IPC --> MS
    IPC --> WS
    ER --> TR
    P1 --> RD
    P2 --> ST
    SV --> TL
    TL --> WH
    TL --> SR
    SR --> T
```

**依赖规则**：
1. `shared` 不依赖任何进程 API，只放类型与纯函数。
2. `main` 内部单向：`index → app-context → 具体模块`；模块之间通过构造函数注入。
3. `preload` 只依赖 `shared` 类型，不依赖 `main`。
4. `renderer/settings` 只通过 preload 暴露的 API 与主进程通信。
5. `mcp` 只依赖 `shared` 与 Node 内置模块，**不 import 任何 Electron 代码**。

---

## 4. 类型定义（`src/shared/types.ts`）

```ts
// 接口契约：跨进程共享类型
export type Tier = 'CALM' | 'IRRITATED' | 'ANGRY' | 'FURIOUS' | 'NUCLEAR';
export type ChangeSource = 'slider' | 'wheel' | 'key' | 'click' | 'hotkey' | 'zero' | 'decay' | 'restore';
export type DecayMode = 'off' | 'slow' | 'standard' | 'fast';
export type Trend = 'rising' | 'falling' | 'steady';

export interface MoodSnapshot {
  anger: number;
  tier: Tier;
  tierLabel: string;
  version: number;
  updatedAt: string;
  lastUserActionAt: string;
  idleSeconds: number;
  trend: Trend;
}

export interface MoodEvent {
  at: string;
  from: number;
  to: number;
  source: ChangeSource;
  tierChanged: boolean;
}

export interface MoodState {
  anger: number;
  version: number;
  updatedAt: string;
  lastUserActionAt: string;
  history: MoodEvent[];
}

export interface ConfigV1 {
  schemaVersion: 1;
  windowX: number | null;
  windowY: number | null;
  decayMode: DecayMode;
  hotkey: string;
  visible: boolean;
}

export interface HeartbeatV1 {
  schemaVersion: 1;
  heartbeatAt: string;
  running: boolean;
}

export interface StateFileV1 extends MoodState {
  schemaVersion: 1;
}

// 接口契约：MCP 对外线格式（snake_case）
export interface MoodSnapshotWire {
  anger: number;
  tier: Tier;
  tier_label: string;
  version: number;
  updated_at: string;
  last_user_action_at: string;
  idle_seconds: number;
  trend: Trend;
}

export interface MoodEventWire {
  at: string;
  from: number;
  to: number;
  source: ChangeSource;
  tier_changed: boolean;
}

export type ErrorCode =
  | 'STATE_WRITE_FAILED'
  | 'CONFIG_WRITE_FAILED'
  | 'CONFIG_CORRUPT'
  | 'STATE_FILE_UNREADABLE'
  | 'MOOD_SERVICE_UNAVAILABLE'
  | 'INVALID_ARGUMENT'
  | 'HOTKEY_CONFLICT'
  | 'HOTKEY_INVALID'
  | 'HOTKEY_UNAVAILABLE'
  | 'TRAY_UNAVAILABLE'
  | 'TRANSPARENCY_UNSUPPORTED'
  | 'POSITION_OUT_OF_SCREEN'
  | 'WINDOW_CREATE_FAILED'
  | 'INSTANCE_UNRESPONSIVE'
  | 'MCP_DISCONNECTED';

export type ToastCode = ErrorCode | 'INFO_DECAY_MODE' | 'INFO_FIRST_RUN';

export interface ToastInput {
  code: ToastCode;
  message: string;
  durationMs?: number;
}

export type HotkeyStatus = 'registered' | 'conflict' | 'invalid' | 'unavailable';

export interface HotkeyState {
  hotkey: string;
  status: HotkeyStatus;
}

export type HotkeyResult =
  | { ok: true; hotkey: string }
  | { ok: false; code: 'HOTKEY_CONFLICT' | 'HOTKEY_INVALID' | 'HOTKEY_UNAVAILABLE' };

export interface WaitOptions {
  afterVersion: number;
  afterAnger: number;   // 调用时快照值，由 tools 读取后传入
  timeoutMs: number;
  minDelta: number;
  tierOnly: boolean;
}

export interface WaitResult extends MoodSnapshotWire {
  timed_out: boolean;
}
```

**常量（`src/shared/constants.ts`）**：

```ts
// 接口契约：全局常量
export const MIN_ANGER = 0;
export const MAX_ANGER = 100;
export const TIER_BOUNDS = [0, 20, 40, 60, 80] as const; // CALM/IRRITATED/ANGRY/FURIOUS/NUCLEAR 下界
export const DECAY_GRACE_MS = 30_000;
export const DECAY_TICK_MS = 60_000;
export const DECAY_FACTOR: Record<DecayMode, number> = { off: 1, slow: 0.95, standard: 0.85, fast: 0.7 };
export const DECAY_ZERO_THRESHOLD = 3;
export const MAX_HISTORY = 100;
export const TREND_WINDOW_MS = 5 * 60_000;
export const TREND_DELTA = 5;
export const HEARTBEAT_INTERVAL_MS = 1_000;
export const HEARTBEAT_STALE_MS = 5_000;
export const WRITE_DEBOUNCE_MS = 10;
export const READ_RETRY_COUNT = 3;
export const READ_RETRY_DELAY_MS = 20;
export const DEFAULT_HOTKEY = 'Control+Alt+Shift+Z';
export const IPC = {
  moodGet: 'mood:get',
  moodSet: 'mood:set',
  moodCommitSlider: 'mood:commit-slider',
  moodAdjust: 'mood:adjust',
  moodZero: 'mood:zero',
  moodChanged: 'mood:changed',
  dragBegin: 'window:drag-begin',
  dragBy: 'window:drag-by',
  dragEnd: 'window:drag-end',
  showToast: 'ui:toast',
  hotkeyGet: 'hotkey:get-state',
  hotkeySubmit: 'hotkey:submit',
  hotkeyClose: 'hotkey:close',
  hotkeyState: 'hotkey:state',
} as const;
```

### 4.1 preload 暴露的 API

```ts
// 接口契约：主挂件窗口
export interface DoomMeterApi {
  getSnapshot(): Promise<MoodSnapshot>;
  setAnger(value: number, source: ChangeSource): Promise<MoodSnapshot>;
  commitSlider(): Promise<MoodSnapshot>;
  adjustAnger(delta: number, source: ChangeSource): Promise<MoodSnapshot>;
  zeroAnger(source: 'zero'): Promise<MoodSnapshot>;
  beginDrag(): void;
  dragBy(dx: number, dy: number): void;
  endDrag(): Promise<{ x: number; y: number }>;
  showToast(input: ToastInput): void;
  onSnapshot(cb: (snapshot: MoodSnapshot) => void): () => void;
}

// 接口契约：快捷键设置窗口
export interface HotkeySettingsApi {
  getState(): Promise<HotkeyState>;
  submit(accelerator: string): Promise<HotkeyResult>;
  close(): void;
  onState(cb: (state: HotkeyState) => void): () => void;
}
```

### 4.2 纯函数与基础类型签名

```ts
// src/shared/tier.ts
export function clampAnger(value: number): number;       // 非有限数→0，四舍五入，钳制 0–100
export function tierOf(anger: number): Tier;
export function tierLabel(tier: Tier): string;
export function isTierChange(from: Tier, to: Tier): boolean;

// src/shared/decay.ts
export function decayOnce(anger: number, mode: DecayMode): number | null; // null 表示不变

// src/shared/trend.ts
export function computeTrend(events: MoodEvent[], currentAnger: number, nowMs: number): Trend;

// src/shared/slider-math.ts
export const SLIDER_TOP_Y = 36;
export const SLIDER_BOTTOM_Y = 204;
export function valueFromY(y: number): number;           // 0–100 整数
export function yFromValue(value: number): number;       // 反算像素 y

// src/shared/errors.ts
export class AppError extends Error {
  constructor(readonly code: ErrorCode, message: string, readonly cause?: unknown);
}
export function isAppError(error: unknown): error is AppError;

// src/shared/time.ts
export interface Clock {
  now(): Date;              // 墙钟，用于时间戳
  monotonicMs(): number;    // 单调时钟，用于冷却/空闲计算
}
export const systemClock: Clock;

// src/main/infra/atomic-json.ts
export async function writeAtomic(filePath: string, data: unknown): Promise<void>;
export async function readJsonSafe<T>(filePath: string): Promise<T | null>;

// src/main/infra/logger.ts
export interface Logger {
  info(event: string, data?: Record<string, unknown>): void;
  warn(event: string, data?: Record<string, unknown>): void;
  error(event: string, data?: Record<string, unknown>): void;
}
```

---

## 5. 主进程模块设计

### 5.1 MoodStore（CLASS-001）

| 项目 | 内容 |
|------|------|
| 类名 | `MoodStore` |
| 类型 | 服务（唯一状态源） |
| 实现功能 | FEAT-002、FEAT-006～FEAT-011、FEAT-019 |
| 依赖 | `HistoryBuffer`、`Clock`、`onPersist`、`onChanged` |

**字段**：
| 字段 | 类型 | 修饰符 | 说明 |
|------|------|--------|------|
| `anger` | number | private | 0–100 |
| `version` | number | private | 单调递增 |
| `updatedAt` | string | private | ISO8601 |
| `lastUserActionAt` | string | private | ISO8601 |
| `history` | HistoryBuffer | private | 最近 100 条 |
| `clock` | Clock | private | 可注入 |
| `onChanged` | `(s: MoodSnapshot) => void` | private | 广播给渲染 |
| `onPersist` | `(s: MoodState) => void` | private | 交给 StateBridge |

**构造函数**：

```ts
new MoodStore({
  clock: Clock;
  history: HistoryBuffer;
  onChanged: (snapshot: MoodSnapshot) => void;
  onPersist: (state: MoodState) => void;
});
```

**方法签名**：
| 方法 | 参数 | 返回 | 说明 |
|------|------|------|------|
| `snapshot` | 无 | `MoodSnapshot` | 组装当前快照（含 idleSeconds/trend） |
| `applyChange` | `value: number, source: ChangeSource` | `MoodSnapshot` | 离散操作入口：点击/快捷键/归零立即写一条历史；`source='slider'` 时只更新值与版本并暂存起点，不写历史 |
| `applyStep` | `delta: number, source: 'wheel' \| 'key'` | `MoodSnapshot` | 步进操作：500ms 内同来源合并为一条历史 |
| `commitSlider` | 无 | `MoodSnapshot` | 滑条松手：若有暂存起点且值变化，写一条 `slider` 汇总历史；无变化只返回快照 |
| `flushHistory` | 无 | void | 退出前提交未完成的历史（滑条/步进窗口） |
| `zero` | 无 | `MoodSnapshot` | 归零；已 0 时只广播不变更历史 |
| `applyDecay` | `mode: DecayMode` | `MoodSnapshot \| null` | 冷却结算；不更新用户操作时间；无变化返回 null |
| `restore` | `state: MoodState` | void | 启动恢复；值 >0 时在启动完成后写一条 `restore` 历史 |
| `subscribe` | `cb: (s: MoodSnapshot) => void` | `() => void` | 订阅快照，返回取消函数 |
| `markUserAction` | 无 | void | 记录 `lastUserActionAt`（拖动窗口不调用） |

**约束**：
- 历史写入路径：`applyChange`（离散）、`commitSlider`（拖动汇总）、`applyStep`（步进合并）、`applyDecay`（冷却）、`restore`（恢复）。
- 滑条拖动：每次 `applyChange(value,'slider')` 实时更新值与版本；松手由渲染层调用 `commitSlider()` 写一条汇总历史。
- 滚轮/键盘：`applyStep` 在 500ms 窗口内合并同来源变化，窗口结束写一条。
- 每次值变化 `version += 1`；相同值不递增、不写历史。

### 5.2 DecayScheduler（CLASS-002）

| 项目 | 内容 |
|------|------|
| 实现功能 | FEAT-011 |
| 职责 | 每 60 秒发出一次 tick；不包含衰减公式 |
| 依赖 | `MoodStore`、`ConfigStore`、`Clock` |

```ts
// 接口契约：类签名
class DecayScheduler {
  constructor(deps: { store: MoodStore; config: ConfigStore; clock: Clock; intervalMs?: number });
  start(): void;
  stop(): void;
  tick(): void; // 测试可直接调用
}
```

`tick()` 行为：读取 `decayMode`；若为 `off` 返回；计算 `now - lastUserActionAt`；≥30s 时调用 `store.applyDecay(mode)`。

### 5.3 HistoryBuffer（CLASS-003）

| 项目 | 内容 |
|------|------|
| 实现功能 | FEAT-015、FEAT-019 |
| 职责 | 环形缓冲，上限 100，时间倒序读取 |

```ts
class HistoryBuffer {
  constructor(max?: number);
  push(event: MoodEvent): void;
  recent(limit: number): MoodEvent[];
  total(): number;
  toArray(): MoodEvent[];
  fromArray(events: MoodEvent[]): void;
  clear(): void;
}
```

### 5.4 WindowShell（CLASS-004）

| 项目 | 内容 |
|------|------|
| 实现功能 | FEAT-001、FEAT-005、FEAT-017、FEAT-020 |
| 职责 | 挂件窗口与设置窗口的创建、显示、隐藏、拖动、越界钳制 |
| 依赖 | `ConfigStore`、`ErrorRouter` |

```ts
class WindowShell {
  constructor(deps: { config: ConfigStore; errors: ErrorRouter; preloadPath: string; rendererUrl: string });
  createMain(): void;
  showInactive(): void;
  show(): void;
  hide(): void;
  toggle(): Promise<boolean>;
  dragBy(dx: number, dy: number): Promise<void>;
  endDrag(): Promise<{ x: number; y: number }>;
  ensureInBounds(): void;
  createSettings(): void;
  closeSettings(): void;
  getVisibility(): boolean;
}
```

**窗口参数**：`frame:false`、`transparent:true`、`resizable:false`、`skipTaskbar:true`、`alwaysOnTop:true`、`show:false`、`webPreferences:{ contextIsolation:true, nodeIntegration:false, sandbox:true, preload }`。

### 5.5 ConfigStore（CLASS-005）

| 项目 | 内容 |
|------|------|
| 实现功能 | FEAT-005、FEAT-012、FEAT-019、FEAT-020 |
| 职责 | 读取/校验/原子写 `config.json`，损坏回落 |

```ts
class ConfigStore {
  constructor(deps: { dir: string; errors: ErrorRouter; logger: Logger });
  async load(): Promise<ConfigV1>;
  get(): ConfigV1;
  async patch(patch: Partial<ConfigV1>): Promise<void>;
  private validate(raw: unknown): ConfigV1;
}
```

默认值：`windowX/windowY=null`、`decayMode='standard'`、`hotkey=DEFAULT_HOTKEY`、`visible=true`。

### 5.5.1 MainStateReader（CLASS-021）

| 项目 | 内容 |
|------|------|
| 实现功能 | FEAT-019 |
| 职责 | 主进程启动时读取并校验 `state.json`，为 `MoodStore.restore` 提供数据 |
| 依赖 | `dir`、`Logger` |

```ts
class MainStateReader {
  constructor(deps: { dir: string; logger: Logger });
  async load(): Promise<MoodState | null>; // 缺失/损坏返回 null，由调用方回落默认
  private validate(raw: unknown): MoodState | null;
}
```

**边界**：只读 `state.json`，不读 `heartbeat.json`（心跳由 StateBridge 写、边车读）；与 `mcp/state-reader.ts` 是两个进程的独立实现，不共享代码。

### 5.6 StateBridge（CLASS-006）

| 项目 | 内容 |
|------|------|
| 实现功能 | FEAT-006、FEAT-011、FEAT-019 |
| 职责 | `state.json` 原子写、`heartbeat.json` 每秒写、退出标记、节流合并 |

```ts
class StateBridge {
  constructor(deps: { dir: string; logger: Logger; debounceMs?: number });
  schedule(state: MoodState): void;      // 10ms 合并，最后一次必写
  async flush(): Promise<void>;          // 退出/关键节点强制写
  async writeHeartbeat(running: boolean): Promise<void>;
  async markExit(): Promise<void>;       // running=false + flush
  private async writeState(state: MoodState): Promise<void>;
}
```

### 5.7 TrayController（CLASS-007）

| 项目 | 内容 |
|------|------|
| 实现功能 | FEAT-010、FEAT-012、FEAT-016、FEAT-017 |
| 职责 | 菜单构建、勾选同步、左键切换、图标脉冲、强制启动条件项、气泡去重 |

```ts
class TrayController {
  constructor(deps: { store: MoodStore; config: ConfigStore; windows: WindowShell; hotkey: HotkeyController; errors: ErrorRouter });
  mount(): void;
  refresh(): void;
  pulseIcon(durationMs: number): void;
  destroy(): void;
}
```

菜单项顺序与 UI §7.10 一致：显示/隐藏、归零、冷却速度、快捷键设置…、[强制启动新实例]、分隔线、退出。

### 5.8 HotkeyController（CLASS-008）

| 项目 | 内容 |
|------|------|
| 实现功能 | FEAT-009、FEAT-020 |
| 职责 | 注册、冲突、挂起/恢复、设置面板提交 |

```ts
class HotkeyController {
  constructor(deps: { config: ConfigStore; store: MoodStore; errors: ErrorRouter });
  async register(accelerator: string): Promise<HotkeyState>;
  suspend(): void;                 // 捕获期间挂起
  async resume(): Promise<void>;   // 捕获结束恢复
  async submit(accelerator: string): Promise<HotkeyResult>;
  state(): HotkeyState;
  unregister(): void;
}
```

### 5.9 SingleInstance（CLASS-009）

| 项目 | 内容 |
|------|------|
| 实现功能 | FEAT-018 |
| 职责 | 单实例锁；第二实例唤起；无响应 5s 提示 |

```ts
class SingleInstance {
  acquire(): boolean;
  onSecondInstance(cb: () => void): void;
  notifyUnresponsive(): void; // 托盘气泡 + 条件菜单项
}
```

### 5.10 ErrorRouter（CLASS-010）

| 项目 | 内容 |
|------|------|
| 实现功能 | 全局错误反馈（FEAT-001/016/017 的异常路径） |
| 职责 | 错误码 → 通道映射与分发；10 分钟去重由底栏（HoverBar/ToastView）与托盘（TrayController）各自维护 |

```ts
class ErrorRouter {
  constructor(deps: { windows: WindowShell; tray: TrayController; logger: Logger });
  notify(code: ErrorCode, message: string, channel?: 'tray' | 'toast' | 'panel' | 'log'): void;
}
```

### 5.11 IpcRouter（CLASS-011）

| 项目 | 内容 |
|------|------|
| 实现功能 | FEAT-002、FEAT-006～FEAT-010、FEAT-017 |
| 职责 | 注册 §6.1 白名单通道；参数校验；调用 MoodStore/WindowShell |

```ts
class IpcRouter {
  constructor(deps: { store: MoodStore; windows: WindowShell; errors: ErrorRouter });
  register(): void;
  private normalizeValue(raw: unknown): number; // 非有限数 → 0；越界钳制
}
```

---

## 6. 渲染进程设计

### 6.1 FaceRenderer（CLASS-012）

| 项目 | 内容 |
|------|------|
| 实现功能 | FEAT-002、FEAT-003、FEAT-008、FEAT-009、FEAT-010 |
| 职责 | 32×32 像素脸绘制、五档表情、呼吸/抖动/血点/光晕、受击与爆发/归零动画 |

```ts
class FaceRenderer {
  constructor(canvas: HTMLCanvasElement, opts: { reducedMotion: boolean; random: () => number });
  setAnger(anger: number): void;
  setTier(tier: Tier): void;
  hit(): void;
  burst(): void;
  relax(): void;
  start(): void;
  stop(): void;
  setReducedMotion(value: boolean): void;
}
```

**渲染策略**：
- 静态层（轮廓、头盔、底色）预绘制到离屏 canvas，仅在档位变化时重绘。
- 动态层（眼睛、嘴、血点、抖动）每帧按 `face-data.ts` 参数绘制。
- `requestAnimationFrame` 驱动；无操作时降频到 30fps；页面不可见时暂停。
- 所有坐标取整，`imageSmoothingEnabled=false`。

### 6.2 SliderController（CLASS-013）

| 项目 | 内容 |
|------|------|
| 实现功能 | FEAT-006、FEAT-007 |
| 职责 | 竖向滑条的值映射、指针捕获、键盘步进、焦点环 |

```ts
class SliderController {
  constructor(el: HTMLElement, opts: { onChange: (value: number, source: ChangeSource) => void; onDragStart: () => void; onDragEnd: () => void });
  setValue(value: number): void;
  valueFromPointerY(y: number): number;
  dispose(): void;
}
```

### 6.3 HoverBar / ToastView / DragGrip（CLASS-014～016）

```ts
class HoverBar {
  constructor(el: HTMLElement, opts: { onZero: () => void });
  show(data: { anger: number; tierLabel: string }): void;
  update(data: { anger: number; tierLabel: string }): void;
  hide(): void;
}

class ToastView {
  constructor(el: HTMLElement, opts?: { dedupMs?: number }); // 默认 10 分钟去重
  show(input: ToastInput): void;
  clear(): void;
}

class DragGrip {
  constructor(el: HTMLElement, opts: { onDrag: (dx: number, dy: number) => void; onEnd: () => void });
  mount(): void;
  dispose(): void;
}
```

### 6.4 InputRouter（CLASS-017）

| 项目 | 内容 |
|------|------|
| 实现功能 | FEAT-004～FEAT-010 |
| 职责 | 统一把 DOM 事件转成"意图"，本地先反馈再调用 API |

```ts
class InputRouter {
  constructor(deps: {
    api: DoomMeterApi;
    face: FaceRenderer;
    slider: SliderController;
    hover: HoverBar;
    toast: ToastView;
    grip: DragGrip;
  });
  mount(): void;
  dispose(): void;
  private handleClickFace(): void;      // +5，封顶 100，100 时不写历史
  private handleWheel(e: WheelEvent): void; // ±1 / Shift ±5 → api.adjustAnger(delta,'wheel')
  private handleKey(e: KeyboardEvent): void; // 焦点在滑条：方向键 ±1/±5、Home/End；焦点在归零：Enter/Space 归零
  private handleSliderEnd(): Promise<void>;  // 松手 → api.commitSlider()
}
```

**节流**：滑条拖动用 rAF 合并视觉更新；`setAnger` IPC 用 10ms trailing 节流，松手必发最终值。

---

## 7. MCP 边车设计

### 7.1 StateReader（CLASS-018）

| 项目 | 内容 |
|------|------|
| 实现功能 | FEAT-013～FEAT-015、FEAT-019 |
| 职责 | 读 `heartbeat.json` 判活；读 `state.json` 取值；重试 3×20ms |

```ts
class StateReader {
  constructor(deps: { dir: string; retryCount?: number; retryDelayMs?: number; staleMs?: number });
  async isOnline(): Promise<boolean>;
  async readState(): Promise<StateFileV1>;   // 失败抛 AppError(STATE_FILE_UNREADABLE)
  async readHeartbeat(): Promise<HeartbeatV1>;
  async close(): Promise<void>;
}
```

### 7.2 WaitHub（CLASS-019）

| 项目 | 内容 |
|------|------|
| 实现功能 | FEAT-014 |
| 职责 | 维护等待者；状态版本变化时按条件唤醒；超时返回 |

```ts
class WaitHub {
  constructor(deps: { reader: StateReader; pollMs?: number });
  async wait(options: WaitOptions): Promise<WaitResult>;
  notify(state: StateFileV1): void;
  dispose(): void;
}
```

**唤醒条件**：`state.version > afterVersion` 且满足 `minDelta`（`|anger - afterAnger|`）或 `tierOnly`（tier 变化）。`afterAnger` 由 `tools.ts` 在调用时先读一次当前状态获得，再传入 `wait()`。超时返回当前快照 + `timed_out=true`。服务离线立即抛 `MOOD_SERVICE_UNAVAILABLE`。

### 7.3 Tools（CLASS-020）

| 项目 | 内容 |
|------|------|
| 实现功能 | FEAT-013～FEAT-015 |
| 职责 | 注册 `get_mood`、`wait_for_mood_change`、`get_mood_history`；字段映射 snake_case |

```ts
export function registerTools(server: McpServer, deps: { reader: StateReader; waitHub: WaitHub }): void;
```

`wire.ts` 提供：
```ts
export function toWire(snapshot: MoodSnapshot): MoodSnapshotWire;
export function eventToWire(event: MoodEvent): MoodEventWire;
```

---

## 8. 关键算法

### 8.1 档位判定（ALGO-001）

**输入**：`anger`（任意 number）　**输出**：`{ tier, label }`

1. 非有限数 → 0；四舍五入取整；钳制到 0–100。
2. 依次比较 `TIER_BOUNDS`：`<20` CALM、`<40` IRRITATED、`<60` ANGRY、`<80` FURIOUS、其余 NUCLEAR。
3. 返回档位与中文标签。

时间复杂度 O(1)，无副作用，可单测。

### 8.2 冷却结算（ALGO-002）

**输入**：`anger`、`mode`、`idleMs`　**输出**：新值或 `null`

1. `mode === 'off'` 或 `idleMs < 30_000` → `null`。
2. `next = Math.floor(anger * DECAY_FACTOR[mode])`。
3. `next < 3` → `0`；否则 `next`。
4. `next === anger` → `null`（避免无变化历史）。

### 8.3 趋势（ALGO-003）

**输入**：历史数组、当前值、当前时间　**输出**：`rising | falling | steady`

1. 过滤出 `now - at ≤ 5 分钟` 的历史。
2. 取窗口内最早一条的 `to`（历史按时间倒序，取数组末元素；无则当前值）。
3. `current - earliest ≥ +5` → rising；`≤ -5` → falling；否则 steady。

### 8.4 原子写（ALGO-004）

**输入**：`path`、`data`　**输出**：成功或抛错

1. 序列化 JSON。
2. 写 `path.<pid>.tmp`。
3. `rename(tmp, path)` 覆盖。
4. `EPERM/EBUSY` 时重试 3 次，间隔 20ms；仍失败抛 `STATE_WRITE_FAILED` / `CONFIG_WRITE_FAILED`。
5. 读取端解析失败重试 3 次；仍失败备份 `.corrupt.<时间戳>` 并回落默认。

### 8.5 滑条映射（ALGO-005）

**输入**：指针 y　**输出**：0–100 整数

```text
topY = 36, bottomY = 204
value = clamp(round((bottomY - y) / (bottomY - topY) * 100), 0, 100)
y = bottomY - (value / 100) * (bottomY - topY)
```

### 8.6 像素脸渲染（ALGO-006）

**输入**：`anger`、`tier`、`time`、`reducedMotion`　**输出**：canvas 帧

1. 根据 tier 选调色板与表情参数（`face-data.ts` 字段取自 UI §7.3：`breathPx`、`periodMs`、`shakePx`、`shakeHz`、`blinkMinMs/blinkMaxMs`、血色与光晕强度）。
2. 档内插值：`t = (anger - tierLower) / (tierUpper - tierLower)`，控制抖动幅度、血色、光晕。
3. 静态层：轮廓、头盔、底色 → 离屏 canvas，仅档位变化时重绘。
4. 动态层：按帧绘制眼睛、嘴、血点；`breath = sin(2π * time / period)`；抖动用确定性伪随机。
5. `reducedMotion` 为真：关闭抖动、血点、脉冲；保留表情切换与数字跳变。

---

## 9. 错误处理与日志

### 9.1 AppError

```ts
class AppError extends Error {
  constructor(public readonly code: ErrorCode, message: string, public readonly cause?: unknown);
}
```

- 所有 IO/解析失败都包成 `AppError`，调用方按 `code` 决定通道。
- UI 侧不抛裸字符串；IPC 失败由 preload 转为 rejected Promise，渲染层显示 Toast。

### 9.2 错误路由表

| 错误码 | 通道 | 去重 |
|--------|------|------|
| `STATE_WRITE_FAILED` / `CONFIG_WRITE_FAILED` | 托盘优先，底栏兜底 | 10 分钟 |
| `HOTKEY_CONFLICT` / `HOTKEY_INVALID` / `HOTKEY_UNAVAILABLE` | 设置面板 + 托盘 | 持续显示，不计入 10 分钟去重 |
| `TRAY_UNAVAILABLE` | 底栏 | 10 分钟 |
| `WINDOW_CREATE_FAILED` | 托盘优先，日志兜底 | 10 分钟 |
| `CONFIG_CORRUPT` / `TRANSPARENCY_UNSUPPORTED` / `POSITION_OUT_OF_SCREEN` | 静默 | — |
| `STATE_FILE_UNREADABLE` / `MOOD_SERVICE_UNAVAILABLE` / `INVALID_ARGUMENT` / `MCP_DISCONNECTED` | agent | — |
| `INSTANCE_UNRESPONSIVE` | 托盘 | 每次会话一次 |

### 9.3 日志
- `%APPDATA%\用户彻底怒了\logs\main.log`，1MB 轮转。
- 只记录：启动/退出、错误码、窗口创建失败、快捷键注册结果、状态文件损坏。
- 不记录：怒气值变化明细、输入内容、屏幕内容。

---

## 10. 并发、生命周期与启动顺序

### 10.1 启动顺序
1. `SingleInstance.acquire()`；失败则唤起已有实例并退出。
2. `ConfigStore.load()` → `StateBridge` 初始化。
3. `MainStateReader.load()` 读取 `state.json`；缺失/损坏返回 null。
4. `MoodStore.restore(state)`（有值时恢复；restore 历史延后到启动完成后写）。
5. `HotkeyController.register(config.hotkey)`；失败走 `HOTKEY_UNAVAILABLE` 并保留默认。
6. `WindowShell.createMain()`；`config.visible=false` 时跳过创建。
7. `TrayController.mount()`；失败走 `TRAY_UNAVAILABLE`。
8. `IpcRouter.register()`。
9. `DecayScheduler.start()`；`StateBridge` 心跳定时器启动。
10. 若恢复值 >0，写一条 `restore` 历史并广播首帧快照。

### 10.2 退出顺序
1. `before-quit` 拦截一次。
2. `MoodStore.flushHistory()`：提交未完成的滑条/步进历史。
3. `StateBridge.markExit()`：写 `heartbeat.running=false`，flush 状态。
4. `HotkeyController.unregister()`。
5. `TrayController.destroy()`；`WindowShell` 销毁。
6. `app.exit(0)`。

### 10.3 并发规则
- 只有主进程写 `state.json` / `config.json`；写队列串行，10ms 合并。
- 边车只读；读取失败重试 3×20ms，不写任何文件。
- 版本号只增不减；相同值不递增。
- 冷却用单调时钟；墙钟只用于展示。

---

## 11. 可测试性设计

| 依赖 | 注入方式 | 测试用途 |
|------|---------|---------|
| 时钟 | `Clock { now(): Date; monotonicMs(): number }` | 冷却、idle、趋势、等待超时 |
| 文件目录 | `dir` 构造参数 | 原子写、损坏回落、MCP 读取 |
| 随机源 | `random: () => number` | 眨眼、血点、抖动可复现 |
| 通知 | `onChanged` / `onPersist` 回调 | 断言广播与落盘调用 |
| 等待轮询 | `pollMs` 构造参数 | 等待唤醒与超时 |
| 主进程状态读取 | `dir` 构造参数 | MainStateReader 缺失/损坏回落 |
| Electron 全局 | 无（`app.requestSingleInstanceLock`） | SingleInstance 仅集成测试：连续启动两次断言只留一个 |
| 故障注入 | 环境变量 `DOOM_METER_TEST_FAULTS` | 仅测试构建读取；逗号分隔：`transparency,tray,window-create,hotkey-registrar,instance-unresponsive`；正常运行不生效 |

> 故障注入只在 `NODE_ENV=test` 或 `app.isPackaged=false` 时读取，发布构建忽略该变量。它只用于验证错误通道与降级，不改变任何用户功能，也不进入全量验收的主路径。

**单元测试清单**：
- `tier.test.ts`：0/19/20/39/40/59/60/79/80/100 边界。
- `decay.test.ts`：30s 门槛、四档系数、<3 归零、相同值不产生变化。
- `trend.test.ts`：5 分钟窗口、±5 边界、空历史。
- `slider-math.test.ts`：上下端点、中点、越界。
- `history-buffer.test.ts`：100 条上限、倒序、序列化恢复。
- `atomic-json.test.ts`：正常写、半截文件重试、损坏备份。
- `wait-hub.test.ts`：版本唤醒、min_delta、tier_only、超时、离线。

**集成测试**：`mcp-tools.test.ts` 用临时目录写 `state.json`/`heartbeat.json`，通过 SDK 客户端调用三个工具，断言 snake_case 字段与错误码。

---

## 12. 功能追溯矩阵（FP-002）

| 功能ID | 代码文件/类 | 方法/接口 |
|--------|------------|----------|
| FEAT-001 | `window-shell.ts` / `WindowShell` | `createMain`、`showInactive` |
| FEAT-002 | `face-renderer.ts` / `FaceRenderer`、`shared/tier.ts` | `setTier`、`tierOf` |
| FEAT-003 | `face-renderer.ts` / `FaceRenderer` | 动画循环、`setAnger` |
| FEAT-004 | `ui/hover-bar.ts` / `HoverBar` | `show`、`update`、`onZero` |
| FEAT-005 | `window-shell.ts`、`ui/drag-grip.ts`、`config-store.ts` | `dragBy`、`endDrag`、`patch` |
| FEAT-006 | `ui/slider.ts`、`mood-store.ts`、`state-bridge.ts` | `valueFromPointerY`、`applyChange`、`commitSlider`、`schedule` |
| FEAT-007 | `input-router.ts`、`shared/slider-math.ts` | `handleWheel`、`handleKey`、`applyStep` |
| FEAT-008 | `input-router.ts`、`face-renderer.ts` | `handleClickFace`、`hit` |
| FEAT-009 | `hotkey-controller.ts`、`mood-store.ts` | `register`、`applyChange(100,'hotkey')` |
| FEAT-010 | `hover-bar.ts`、`tray-controller.ts`、`mood-store.ts` | `onZero`、菜单归零、`zero` |
| FEAT-011 | `decay-scheduler.ts`、`shared/decay.ts`、`mood-store.ts` | `tick`、`decayOnce`、`applyDecay` |
| FEAT-012 | `tray-controller.ts`、`config-store.ts` | 子菜单、`patch({decayMode})` |
| FEAT-013 | `mcp/tools.ts`、`mcp/wire.ts` | `get_mood`、`toWire` |
| FEAT-014 | `mcp/wait-hub.ts` | `wait`、`notify` |
| FEAT-015 | `mcp/tools.ts`、`history-buffer.ts` | `get_mood_history`、`recent` |
| FEAT-016 | `tray-controller.ts` | `mount`、`refresh` |
| FEAT-017 | `window-shell.ts`、`tray-controller.ts` | `show/hide/toggle` |
| FEAT-018 | `single-instance.ts` | `acquire`、`onSecondInstance` |
| FEAT-019 | `config-store.ts`、`state-bridge.ts`、`main/infra/state-reader.ts`、`atomic-json.ts` | `load/patch`、`schedule/flush`、`MainStateReader.load`、`writeAtomic` |
| FEAT-020 | `hotkey-controller.ts`、`settings/settings.ts` | `submit`、`suspend`、面板提交 |

**覆盖结论**：20/20 功能有代码承接。CLASS-001～021 中，业务类全部映射到功能；`ErrorRouter`、`IpcRouter`、`MainStateReader`、`Logger`、`Clock` 为基础设施类，不引入功能清单之外的业务行为。

---

## 13. 验证记录

| 验证维度 | 结果 | 说明 |
|---------|------|------|
| 模块内聚与低耦合 | 通过 | 按进程分目录，shared 无副作用 |
| 接口最小化 | 通过 | IPC 白名单与系统 §6.1 一致，新增 commitSlider 已回写系统 |
| 命名规范 | 通过 | PascalCase/camelCase/UPPER_SNAKE/kebab-case |
| 类型完整（无 any） | 通过 | 全部签名显式类型 |
| 功能追溯 | 通过 | 20/20 |
| 可测试性 | 通过 | 时钟/路径/随机/回调可注入 |
| 无实现代码越界 | 通过 | 只给签名与算法步骤 |
| 独立子 Agent 验证（第 1 轮，2026-12-02 20:26:00） | 不通过 → 已修 | PASS 6 / WARN 10 / FAIL 3：①缺主进程状态读取入口，restore 入参悬空；②滑条拖动会写数十条历史，与"松手汇总"冲突；③`afterAnger`、`tierOf/decayOnce/writeAtomic`、`Logger`、`AppError` 悬空，趋势字段用错 |
| 第 1 轮 FAIL/WARN 修复（2026-12-02 20:26:00） | 已修复 | ①新增 `MainStateReader` 并重排启动顺序；②系统 §6.1 新增 `commitSlider`，代码补 API/IPC/MoodStore 暂存历史与 InputRouter 松手提交；③补 `afterAnger`、纯函数签名、Logger/AppError、趋势改 `to`；④错误通道拆行、去重归 HoverBar/ToastView 与 TrayController；⑤合并 MoodState/StateFileV1、移除 wire 的 timed_out、ToastCode 支持提示类；⑥补测试注入点与基础设施类说明 |
| 独立子 Agent 验证（第 2 轮，2026-12-02 20:30:00） | 通过 | 3 项 FAIL 全闭合；2 项非阻塞 WARN 已收尾：补 `writeAtomic`/`Clock` 签名、系统 wire 移除 `timed_out` |
