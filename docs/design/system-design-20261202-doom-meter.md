# 系统设计 - 用户彻底怒了（DOOM METER）

## 文档信息
| 项目 | 内容 |
|------|------|
| 文档版本 | v1.1.2 |
| 创建日期 | 2026-12-02 16:15:38 |
| 最后更新 | 2026-12-02 20:25:00 |
| 设计类型 | 系统设计（S3 技术轨，WF-LEAN 吸收架构要素） |
| 上游输入 | [需求](requirement-design-20261202-doom-meter.md)（G1）、[功能](feature-design-20261202-doom-meter.md)（G2）、[方案](solution-design-20261202-doom-meter.md)（G3）、[交互](interaction-design-20261202-doom-meter.md)（G4-X1）、[UI](ui-design-20261202-doom-meter.md)（G4-X2） |
| 状态 | 草稿 → 待验证 → 待 G4-T 定稿 |

---

## 1. 系统概述

### 1.1 系统目标
让一个常驻 Windows 桌面的极简挂件稳定地完成三件事：把用户情绪变成 0–100 的可信状态、把状态在 50ms 内反映到视觉、把状态在 200ms 内提供给 agent 且永不写入。

### 1.2 系统边界
- **范围内**：窗口与渲染、情绪状态与冷却、系统集成（托盘/快捷键/单实例）、本地持久化、MCP 只读服务、状态桥。
- **范围外**：多情绪维度、云同步、agent 写入情绪、安装包与自动更新、跨平台、音效、历史图表 UI。

### 1.3 利益相关者
| 角色 | 关注点 | 期望 |
|------|--------|------|
| USER-01 用户 | 不挡视线、不抢焦点、操作跟手 | 任何操作 50ms 内有视觉反馈 |
| AGENT-01 编码 agent | 数据新鲜、语义明确、可等待 | 一次调用拿到快照，等待能被唤醒 |
| 维护者（本人） | 结构清晰、故障可定位 | 单进程写入、边车只读、日志可查 |

### 1.4 约束条件
| 类型 | 内容 |
|------|------|
| 平台 | Windows 10 1809+ / Windows 11；单机；无管理员权限要求 |
| 运行时 | Electron 43 + Node 24.11.1；MCP SDK 1.32.2（stdio） |
| 性能 | 空闲 CPU <1%，内存 <150MB，启动到可见 ≤3s |
| 安全 | 不监听端口、不发网络请求、MCP 只读、不记录输入 |
| 分发 | 本地运行，不做安装包与签名 |

---

## 2. L0 决策记录表

| 序号 | 时间戳 | 决策点 | 方案A | 方案B | 方案C | 用户选择 | 选择理由 |
|------|--------|--------|-------|-------|-------|----------|----------|
| SY-01 | 2026-12-02 16:15:38 | 状态桥实现 | JSON 文件 + 原子写 + 监听/轮询 | 本机 HTTP | 命名管道 | 方案A（Agent 决策） | 无端口、无鉴权、崩溃后文件仍在；50ms 轮询满足 200ms |
| SY-02 | 2026-12-02 16:15:38 | 写入权归属 | 仅主进程写 | 渲染进程直写 | 边车写 | 方案A（Agent 决策） | 单一写者消除竞态；渲染只发意图 |
| SY-03 | 2026-12-02 16:15:38 | 历史缓存位置 | 主进程内存环形缓冲 + 落盘 | 仅内存 | 仅落盘 | 方案A（Agent 决策） | 重启可恢复，agent 查询无需读全量 |
| SY-04 | 2026-12-02 16:15:38 | 冷却时钟 | 单调时钟 | 系统墙钟 | 两者混用 | 方案A（Agent 决策） | 睡眠/改时间不产生错误衰减 |
| SY-05 | 2026-12-02 16:15:38 | 边车活性判定 | 心跳时间戳 5s | 进程探测 | 文件锁 | 方案A（Agent 决策） | 跨进程最简单可靠，退出后立即失效 |

---

## 3. 架构要素（WF-LEAN 强制章节）

### 3.1 分层结构与技术栈

| 层 | 组成 | 技术 | 职责 |
|----|------|------|------|
| 表现层 | 渲染进程 | HTML/CSS/Canvas 2D | 像素脸、滑条、底栏、受击与爆发动画 |
| 桥接层 | preload | contextBridge | 只暴露白名单 API，隔离 Node |
| 应用层 | 主进程 | Electron 43 + TypeScript | 状态中枢、冷却调度、IPC 路由、窗口管理 |
| 集成层 | 主进程 | Electron Tray / globalShortcut / app lock | 托盘、全局快捷键、单实例 |
| 基础设施层 | 主进程 + 文件系统 | fs 原子写、fs.watch | 配置与状态持久化、心跳 |
| 外部接口层 | MCP 边车 | Node 24 + @modelcontextprotocol/sdk 1.32.2 | stdio 只读工具、等待唤醒 |
| 构建 | Vite + TypeScript | Vite（版本在 PH-001 锁定） | 一次构建产出主进程、渲染、preload、边车四入口到 `dist/` |

**技术栈依据**：方案 G3 已定 Electron 43 + Node 24 + MCP SDK 1.32.2；版本均在本机或 npm 当前可得。

### 3.2 模块边界与依赖方向

```mermaid
graph TB
    subgraph L1["表现层（渲染进程）"]
        R1[SYS-MOD-004 像素脸渲染]
        R2[SYS-MOD-005 输入控制器]
        R3[SYS-MOD-006 底栏与提示]
    end
    subgraph L2["桥接层"]
        P1[preload 白名单 API]
    end
    subgraph L3["应用层（主进程）"]
        A1[SYS-MOD-001 窗口壳]
        A2[SYS-MOD-002 情绪状态中枢]
        A3[SYS-MOD-003 冷却调度器]
        A4[SYS-MOD-014 历史环形缓冲]
    end
    subgraph L4["集成层"]
        I1[SYS-MOD-007 托盘控制器]
        I2[SYS-MOD-008 快捷键控制器]
        I3[SYS-MOD-009 单实例]
    end
    subgraph L5["基础设施层"]
        F1[SYS-MOD-010 配置存储]
        F2[SYS-MOD-011 状态桥写入器]
    end
    subgraph L6["外部接口层"]
        M1[SYS-MOD-012 MCP 边车]
        M2[SYS-MOD-013 等待中枢]
    end

    R2 --> P1
    R1 --> P1
    R3 --> P1
    P1 --> A1
    P1 --> A2
    A1 --> A2
    A2 --> A3
    A2 --> A4
    A2 --> F2
    A2 --> F1
    A1 --> I1
    I1 --> A2
    I1 --> F1
    I2 --> A2
    I3 --> A1
    I2 --> F1
    F2 -. 状态文件 .-> M1
    M1 --> M2
```

**依赖方向规则**：
1. 表现层只能通过 preload 调用主进程，禁止直接访问文件系统或 Node。
2. 主进程是唯一写者；冷却、快捷键、托盘、IPC 都汇入 `MoodStore` 的单一变更入口。
3. 边车只读状态文件，反向不写；主进程不知道边车是否存在。
4. 基础设施层不依赖业务层，只提供读写原语。

### 3.3 接口契约（摘要）

| 契约 | 位置 | 详细定义 |
|------|------|---------|
| 渲染 ↔ 主进程 IPC | preload 白名单 | §6.1 |
| 主进程 ↔ 状态文件 | `state.json` | §6.2 |
| 主进程 ↔ 配置文件 | `config.json` | §6.3 |
| 边车 ↔ MCP 客户端 | stdio JSON-RPC | §6.4 |
| 主进程 ↔ 边车 | 状态文件 + 心跳 | §6.2、§6.5 |

---

## 4. 子系统划分

### 4.1 子系统清单

| 子系统ID | 名称 | 职责 | 优先级 | 依赖 |
|---------|------|------|--------|------|
| SUB-001 | 桌面壳与窗口 | 创建无边框透明置顶窗口、非激活显示、拖动、显示/隐藏、崩溃重建 | 高 | SUB-002 |
| SUB-002 | 情绪状态中枢 | 唯一状态源：接收变更意图、钳制、判档、版本递增、历史、落盘、广播 | 高 | SUB-005 |
| SUB-003 | 界面渲染 | 像素脸、滑条、底栏、提示、动画；只发意图不改状态 | 高 | SUB-001、SUB-002 |
| SUB-004 | 系统集成 | 托盘菜单、全局快捷键、单实例唤起 | 中 | SUB-002、SUB-005 |
| SUB-005 | 持久化与状态桥 | 配置/状态原子写、心跳、损坏回落 | 高 | 无 |
| SUB-006 | MCP 服务 | stdio 三工具、等待唤醒、服务不可用判定 | 高 | SUB-005 |

### 4.2 子系统关系图

```mermaid
graph LR
    S3[SUB-003 界面渲染] --> S1[SUB-001 窗口壳]
    S3 --> S2[SUB-002 状态中枢]
    S1 --> S2
    S4[SUB-004 系统集成] --> S2
    S4 --> S5[SUB-005 持久化与状态桥]
    S2 --> S5
    S6[SUB-006 MCP 服务] -. 只读 .-> S5
```

### 4.3 子系统边界

| 子系统 | 负责 | 不负责 |
|--------|------|--------|
| SUB-001 | 窗口生命周期、坐标、焦点、显示状态 | 数值逻辑、菜单内容、MCP |
| SUB-002 | 数值、版本、时间戳、历史、冷却结算 | 视觉表现、文件格式细节、托盘交互 |
| SUB-003 | 渲染与输入采集 | 直接写文件、直接改状态、窗口 API |
| SUB-004 | 菜单项、快捷键注册、单实例锁 | 数值计算、渲染 |
| SUB-005 | 原子写、读校验、损坏备份、心跳 | 业务规则、UI |
| SUB-006 | 工具 schema、等待条件、错误语义 | 修改状态、写文件、启动挂件 |

---

## 5. 系统组合运行视图（SC-001）

### 5.1 运行时协作图

```mermaid
graph TB
    U[用户] -->|拖动/滚轮/点击/快捷键| R[渲染进程 + 快捷键]
    R -->|IPC 意图| M[主进程状态中枢]
    T[托盘] -->|归零/档位/显示| M
    D[冷却调度器] -->|定时结算| M
    M -->|广播快照| R
    M -->|原子写 state.json / 1s 写 heartbeat.json| FS[(state.json / heartbeat.json)]
    F[配置文件] --> M
    M --> C[config.json]
    S[MCP 边车] -->|监听/轮询| FS
    A[Agent] -->|stdio| S
```

### 5.2 数据流转图

```mermaid
flowchart LR
    I1[滑条/滚轮/键盘/点击] --> P1[输入控制器]
    I2[全局快捷键] --> P1
    I3[托盘菜单] --> P1
    I4[冷却时钟] --> P1
    P1 --> V[钳制与判档]
    V --> S[写内存状态 + 版本+1]
    S --> H[追加历史]
    S --> R[广播渲染]
    S --> W[节流原子写]
    W --> F[(state.json)]
    F --> B[边车读取]
    B --> Q[MCP 工具返回]
```

### 5.3 模块职责与消费关系矩阵

| 模块 | 所属子系统 | 职责 | 消费者 | 是否孤儿 |
|------|-----------|------|--------|---------|
| SYS-MOD-001 窗口壳 | SUB-001 | 挂件窗口创建/焦点/拖动位移/显示，设置面板窗口创建与关闭 | 主进程入口、托盘、单实例 | 否 |
| SYS-MOD-002 情绪状态中枢 | SUB-002 | 唯一状态源与变更入口 | IPC、快捷键、托盘、冷却、状态桥 | 否 |
| SYS-MOD-003 冷却调度器 | SUB-002 | 每 60s 发出 tick，不含业务规则 | 状态中枢 | 否 |
| SYS-MOD-004 像素脸渲染 | SUB-003 | 五档表情与动效 | 渲染进程 UI | 否 |
| SYS-MOD-005 输入控制器 | SUB-003 | 采集滑条/滚轮/键盘/点击/握条意图 | 渲染进程 UI | 否 |
| SYS-MOD-006 底栏与提示 | SUB-003 | 读数、归零、Toast，含 10 分钟去重 | 渲染进程 UI | 否 |
| SYS-MOD-007 托盘控制器 | SUB-004 | 菜单与动作路由、左键显示/隐藏、动态"强制启动新实例"项、托盘图标状态（红色脉冲）、托盘气泡去重 | 主进程入口 | 否 |
| SYS-MOD-008 快捷键控制器 | SUB-004 | 注册、冲突、回退、捕获期挂起/恢复 | 主进程入口、设置面板 | 否 |
| SYS-MOD-009 单实例 | SUB-004 | 锁与唤起 | 主进程入口 | 否 |
| SYS-MOD-010 配置存储 | SUB-005 | 配置读写与校验 | 窗口壳、托盘、快捷键 | 否 |
| SYS-MOD-011 状态桥写入器 | SUB-005 | 原子写状态与心跳 | 状态中枢、边车 | 否 |
| SYS-MOD-012 MCP 边车 | SUB-006 | 三工具与错误 | Agent 客户端 | 否 |
| SYS-MOD-013 等待中枢 | SUB-006 | 等待条件与超时 | 边车 | 否 |
| SYS-MOD-014 历史环形缓冲 | SUB-002 | 最近 100 条变化 | 状态中枢、边车 | 否 |

**结论**：14 个模块全部有明确消费者，无孤儿模块。

> 拖动职责划分：SYS-MOD-005 只采集"按住握条、位移、松手"意图；SYS-MOD-001 负责把位移应用到窗口并按工作区钳制。两者不重复实现拖动逻辑。

> 冷却职责划分：SYS-MOD-003 只提供定时 tick；衰减公式、30 秒空闲判定、归零阈值全部在 SYS-MOD-002 内完成，避免双向依赖。

### 5.4 基础设施先行核对（SC-005）

| 基础设施 | 是否先于业务模块定义 | 落点 |
|---------|-------------------|------|
| 窗口入口与显示状态 | 是 | SUB-001、§6.1 `getSnapshot/onSnapshot` 与窗口显示状态 |
| 托盘与快捷键入口 | 是 | SUB-004、§6.1 |
| 状态文件与心跳 | 是 | SUB-005、§6.2 |
| 全局错误与降级 | 是 | §9.1 失败矩阵 + §9.2 错误码 |
| 空/满/禁用状态 | 是 | UI §4.5 已定义，系统侧由 anger 0/100 与 visible 驱动 |

---

## 6. 接口契约（L3）

### 6.1 渲染进程 ↔ 主进程

**通道白名单（preload 暴露）**：

```ts
// 接口契约：渲染进程可调用的全部能力
interface DoomMeterApi {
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

// 独立设置窗口的白名单 API（与主挂件窗口分离）
interface HotkeySettingsApi {
  getState(): Promise<HotkeyState>;
  submit(accelerator: string): Promise<HotkeyResult>;
  close(): void;
  onState(cb: (state: HotkeyState) => void): () => void;
}

type ChangeSource = 'slider' | 'wheel' | 'key' | 'click' | 'hotkey' | 'zero' | 'decay' | 'restore';
type Tier = 'CALM' | 'IRRITATED' | 'ANGRY' | 'FURIOUS' | 'NUCLEAR';

interface MoodSnapshot {
  anger: number;
  tier: Tier;
  tierLabel: string;
  version: number;
  updatedAt: string;
  lastUserActionAt: string;
  idleSeconds: number;
  trend: 'rising' | 'falling' | 'steady';
}

interface HotkeyState {
  hotkey: string;
  status: 'registered' | 'conflict' | 'invalid' | 'unavailable';
}

type HotkeyResult =
  | { ok: true; hotkey: string }
  | { ok: false; code: 'HOTKEY_CONFLICT' | 'HOTKEY_INVALID' | 'HOTKEY_UNAVAILABLE' };

interface ToastInput {
  code: string;
  message: string;
  durationMs?: number;
}
```

> 隐藏、退出、快捷键设置入口由托盘菜单在主进程内直接触发，不经过渲染进程 API；渲染进程只负责挂件本体。设置面板是独立窗口，使用 `HotkeySettingsApi`，主挂件窗口不暴露该方法。
>
> 托盘气泡与托盘图标状态由主进程直接调用系统托盘能力，不经过渲染进程，因此不在 `DoomMeterApi` 中；错误提示的 10 分钟去重由 SYS-MOD-006（底栏）与 SYS-MOD-007（托盘）各自维护。设置面板窗口的创建、置顶与关闭由 SYS-MOD-001 负责。

**IPC 行为约定**：

| 调用 | 输入约束 | 输出 | 失败表现 |
|------|---------|------|---------|
| `setAnger` | 整数；越界一律钳制并回显生效值 | 新快照 | IPC 异常 → 渲染重试一次，仍失败显示 Toast |
| `commitSlider` | 无；松手时调用，提交本次拖动的汇总历史 | 最终快照 | 无未提交变化时返回当前快照 |
| `adjustAnger` | −100…100 整数；越界钳制 | 新快照 | 同上 |
| `zeroAnger` | 无 | 新快照 | 同上 |
| `beginDrag/dragBy/endDrag` | 像素位移；主进程按工作区钳制 | 松手坐标 | 越界钳制，不报错 |
| `onSnapshot` | 订阅 | 取消函数 | 主进程重启后重新订阅 |
| `showToast` | code + message | 无 | 静默失败，不阻塞 |
| `HotkeySettingsApi.getState` | 无 | 当前组合键与注册状态 | 读取失败返回 `status='unavailable'` |
| `HotkeySettingsApi.submit` | 合法加速键字符串；提交前临时挂起全局快捷键，结束后恢复 | 成功/冲突/非法/不可用 | 冲突保留旧值并返回对应 code；不可用返回 `HOTKEY_UNAVAILABLE` |
| `HotkeySettingsApi.close` | 无 | 无 | 关闭面板，不修改 |

> 滑条拖动协议：拖动中每次 `setAnger(value,'slider')` 只更新值与版本并实时广播；松手调用 `commitSlider()` 写一条 `source=slider` 的汇总历史（起点 → 终点）。这样既满足实时可读，又不会刷出上百条历史。

### 6.2 状态文件 `state.json`

**位置**：`%APPDATA%\用户彻底怒了\state.json`

```ts
// 接口契约：状态文件结构（主进程唯一写，边车只读）
interface StateFileV1 {
  schemaVersion: 1;
  anger: number;              // 0–100
  version: number;            // 单调递增（含冷却）
  updatedAt: string;          // ISO8601，最后一次数值变化（含冷却）
  lastUserActionAt: string;   // ISO8601，最后一次人工操作
  history: MoodEvent[];       // 最多 100 条，时间倒序
  lastChangeSource: ChangeSource;   // 最近一次数值变化来源（含 decay）
  lastUserChangeVersion: number;    // 最近一次用户操作造成的版本号；冷却不推进
}

interface MoodEvent {
  at: string;
  from: number;
  to: number;
  source: ChangeSource;
  tierChanged: boolean;
}
```

**位置**：`%APPDATA%\用户彻底怒了\heartbeat.json`

```ts
// 接口契约：活性心跳（与状态文件分离，避免每秒重写历史）
interface HeartbeatV1 {
  schemaVersion: 1;
  heartbeatAt: string;  // 每 1s 刷新
  running: boolean;     // 退出前置 false
}
```

**写入规则**：
- `state.json`：临时文件 `state.json.tmp` 写完 → `rename` 覆盖；同一目录，保证原子。
- `state.json` 只在数值/历史变化时写，10ms 节流合并，最后一次必写；退出前强制 flush。
- `heartbeat.json`：每 1s 写一次（单字段小文件）；退出流程先写 `running:false` 再结束进程。
- 读取端遇到解析失败重试 3 次（间隔 20ms）；仍失败则视为不可读。
- `tier` / `tierLabel` 不落盘，由边车按 BR-001 从 `anger` 推导，避免双份真相。

### 6.3 配置文件 `config.json`

**位置**：`%APPDATA%\用户彻底怒了\config.json`

```ts
// 接口契约：本地配置结构
interface ConfigV1 {
  schemaVersion: 1;
  windowX: number | null;
  windowY: number | null;
  decayMode: 'off' | 'step' | 'slow' | 'standard' | 'fast';
  hotkey: string;      // 例如 "Control+Alt+Shift+Z"
  visible: boolean;
}
```

**校验规则**：字段缺失或类型错误 → 该字段回落默认值；整份损坏 → 备份为 `config.corrupt.<时间戳>.json` 并重建默认配置。

### 6.4 MCP 工具（边车对 agent）

**传输**：stdio JSON-RPC；边车由 MCP 客户端拉起。

| 工具 | 输入 | 输出（对外统一 snake_case） |
|------|------|------|
| `get_mood` | 无 | `MoodSnapshotWire` |
| `wait_for_mood_change` | `after_version?`、`timeout_seconds?`（1–300，默认 30）、`min_delta?`（0–100，默认 0）、`tier_only?`（默认 false） | `MoodSnapshotWire & { timed_out: boolean }` |
| `get_mood_history` | `limit?`（1–100，默认 20） | `{ events: MoodEventWire[]; total: number }` |

**资源与推送**：边车暴露只读资源 `mood://current`（JSON 快照），并声明 `resources.subscribe`。客户端订阅后，仅在「用户手动修改」时发送 `notifications/resources/updated`；自动冷却造成的版本变化不推送。`wait_for_mood_change` 同样只响应用户操作（依据 `lastUserChangeVersion`），避免 5 秒一次的冷却把等待刷爆。

**服务端 instructions**：`initialize` 响应携带一段简短说明，要求 agent 每次收到新请求先调用 `get_mood`，并自行决定如何回应；不包含按档位给出的行为建议。

```ts
// 接口契约：MCP 对外线格式（snake_case，严格对齐需求 §10）
interface MoodSnapshotWire {
  anger: number;
  tier: Tier;
  tier_label: string;
  version: number;
  updated_at: string;
  last_user_action_at: string;
  idle_seconds: number;
  trend: 'rising' | 'falling' | 'steady';
}

interface MoodEventWire {
  at: string;
  from: number;
  to: number;
  source: ChangeSource;
  tier_changed: boolean;
}
```

> 命名规则：进程内（IPC、内存、状态文件）统一 camelCase；跨 MCP 边界一律 snake_case，由边车在序列化时做字段映射。`tier_label`、`idle_seconds`、`trend` 均由边车从 `anger` 与时间戳推导，不落盘。

**错误语义**：

| 错误码 | 触发 | 返回给 agent |
|--------|------|-------------|
| `MOOD_SERVICE_UNAVAILABLE` | 心跳文件缺失 / `running=false` / `heartbeatAt` 超过 5s | 明确错误，不返回旧值 |
| `STATE_FILE_UNREADABLE` | 连续解析失败 | 明确错误，附重试建议 |
| `INVALID_ARGUMENT` | 参数类型错误（数值越界一律钳制） | 参数错误说明 |
| `MCP_DISCONNECTED` | 等待中客户端断开 | 连接错误 |

### 6.5 主进程 ↔ 边车（状态桥）

| 项目 | 约定 |
|------|------|
| 传输 | 只读文件，单向 |
| 写入方 | 主进程，原子替换 |
| 读取方 | 边车，`fs.watch` + 50ms 轮询兜底 |
| 活性 | 读 `heartbeat.json`：`running=true` 且 `heartbeatAt` 距今 ≤5s 视为在线；`running=false` 立即判离线 |
| 延迟目标 | 变化到边车可读 ≤80ms；等待唤醒 ≤200ms |
| 失败处理 | 读失败重试 3 次（间隔 20ms）；仍失败返回 `STATE_FILE_UNREADABLE` |

---

## 7. 数据模型与关键流程

### 7.1 数据实体

```mermaid
erDiagram
    MOOD_STATE ||--o{ MOOD_EVENT : "history"
    MOOD_STATE {
        int anger
        int version
        string updatedAt
        string lastUserActionAt
    }
    MOOD_EVENT {
        string at
        int from
        int to
        string source
        bool tierChanged
    }
    CONFIG {
        int windowX
        int windowY
        string decayMode
        string hotkey
        bool visible
    }
    HEARTBEAT {
        string heartbeatAt
        bool running
    }
```

### 7.2 一次数值变化的完整路径

```mermaid
sequenceDiagram
    participant U as 用户
    participant R as 渲染进程
    participant M as 主进程 MoodStore
    participant F as state.json
    participant S as MCP 边车
    participant A as Agent

    U->>R: 拖动滑条到 68
    R->>R: 本地先更新滑块与表情
    R->>M: setAnger(68, 'slider')
    M->>M: 钳制 → 判档 → version+1 → 历史
    M-->>R: 快照广播
    M->>F: 10ms 节流原子写（心跳走 heartbeat.json）
    S->>F: watch/50ms 轮询
    A->>S: wait_for_mood_change(after_version=N)
    S-->>A: 返回 anger=68, timed_out=false
```

### 7.3 启动与恢复

```mermaid
sequenceDiagram
    participant App as 主进程
    participant C as config.json
    participant S as state.json
    participant W as 窗口
    participant H as 快捷键

    App->>C: 读取配置（位置/档位/快捷键/可见性）
    App->>S: 读取状态（怒气/版本/历史）
    App->>App: 校验并回落非法字段
    App->>H: 注册快捷键（失败保留默认并标记）
    alt visible = true
        App->>W: 创建窗口（非激活显示）
        W-->>App: 首帧可见
    else visible = false
        App->>App: 不创建窗口，托盘与 MCP 继续运行
    end
    App->>App: 若 anger>0 写一条 restore 历史
```

### 7.4 冷却结算

```mermaid
flowchart TD
    A[按档位间隔触发：step 5s / 指数 60s] --> B{decayMode=off?}
    B -->|是| Z[不结算]
    B -->|否| C{空闲 ≥ 档位门槛? step 5s / 指数 30s}
    C -->|否| Z
    C -->|是| D{step 档?}
    D -->|是| E[anger = max(0, anger - 1)]
    D -->|否| F[按系数计算并向下取整，结果 <3 归零]
    E --> I[版本+1, source=decay]
    F --> I
    I --> J[广播 + 节流落盘]
```

**速率常量**：

| 档位 | 速率 | 半衰期 / 归零时间（约） | 说明 |
|------|------|----------------------|------|
| `off` | — | — | 不结算，数值冻结 |
| `step` | 每 5 秒 −1 | 100 → 0 约 8.3 分钟 | 默认 |
| `slow` | ×0.95 / 分钟 | 13.5 分钟 | 慢速回落 |
| `standard` | ×0.85 / 分钟 | 4.3 分钟 | 指数档默认手感 |
| `fast` | ×0.70 / 分钟 | 1.9 分钟 | 快速回落 |

**算例**：怒气 80、step 档、空闲 35 秒 → 约 75（每 5 秒 -1）；怒气 80、标准档、空闲 90 秒 → `floor(80 × 0.85) = 68`。step 档的 `decay` 历史按 60 秒合并成一条，避免刷满 100 条上限。

### 7.5 趋势计算
- 取最近 5 分钟内最早一条历史值与当前值比较。
- 差值 ≥+5 → `rising`；≤−5 → `falling`；其余 `steady`；无历史 → `steady`。

---

## 8. 状态管理与并发

### 8.1 单一写者
- 主进程 `MoodStore` 是唯一写入者；所有来源通过一个 `applyChange` 入口。
- 渲染进程的滑条只发意图，先在本地做视觉反馈，收到快照后校准，避免双源。

### 8.2 写入串行化
- 变更进入写队列，10ms 合并窗口；队列中只保留最新值。
- `state.json` 与 `config.json` 使用同一原子写工具；互不阻塞（不同文件）。

### 8.3 读端一致性
- 边车读取时若遇到半截文件（rename 前后），重试 3 次（间隔 20ms）；版本号只增不减。
- 心跳与值分别原子写：`heartbeat.json` 只承载活性，`state.json` 只承载值；边车先判活性再取值，避免"值更新但心跳旧"或反之。

### 8.4 时间语义
- 冷却用单调时钟计算间隔；墙钟只用于展示时间戳。
- 休眠唤醒后只结算一次，避免补写大量历史。

### 8.5 单实例
- `app.requestSingleInstanceLock()`；第二实例唤醒已有窗口后退出。
- 已有实例 5 秒无响应 → 托盘气泡提示并出现"强制启动新实例"，用户确认后接管；托盘不可用时记录日志后直接接管。

### 8.6 关键状态机

**冷却状态机**

```mermaid
stateDiagram-v2
    [*] --> FRESH
    FRESH --> WAITING : anger>0 且空闲 <30s
    WAITING --> WAITING : 用户操作（重置计时）
    WAITING --> FRESH : anger 降到 0
    WAITING --> DECAYING : 空闲≥30s 且档位≠off
    DECAYING --> WAITING : 用户操作
    DECAYING --> FRESH : anger 降到 0
    FRESH --> DISABLED : 档位切到 off
    WAITING --> DISABLED : 档位切到 off
    DECAYING --> DISABLED : 档位切到 off
    DISABLED --> FRESH : 档位切回非 off
```

**边车可用性状态机**

```mermaid
stateDiagram-v2
    [*] --> STARTING
    STARTING --> ONLINE : 读到 running=true 且心跳≤5s
    STARTING --> UNAVAILABLE : 文件缺失 / 解析失败
    ONLINE --> UNAVAILABLE : running=false 或心跳>5s
    UNAVAILABLE --> ONLINE : 心跳恢复且 running=true
    ONLINE --> STOPPED : 客户端断开
    UNAVAILABLE --> STOPPED : 客户端断开
    STOPPED --> [*]
```

| 状态 | 判定 | 工具行为 |
|------|------|---------|
| ONLINE | `running=true` 且心跳 ≤5s | 正常返回 |
| UNAVAILABLE | 文件缺失 / 解析连续失败 / `running=false` / 心跳 >5s | 返回 `MOOD_SERVICE_UNAVAILABLE` 或 `STATE_FILE_UNREADABLE` |
| STOPPED | 客户端断开 | 清理等待，不再响应 |

---

## 9. 失败场景与降级（SC-004）

### 9.1 跨模块契约失败矩阵

| 契约 | Happy | Error（可恢复） | Failure（不可恢复） | Edge | 超时/重试 |
|------|-------|----------------|--------------------|------|-----------|
| 渲染 → 主进程 IPC | 返回新快照 | 参数非法 → 钳制后返回 | 主进程崩溃 → 应用重启并恢复 | 连发 100 次 → 合并写，最终值一致 | 500ms 超时重试 1 次 |
| 主进程 → 状态文件 | 原子写成功 | 写失败 → 托盘提示 + 下次重试 | 磁盘不可写 → 仅内存运行 | 高频变化 → 10ms 合并 | 下次操作重试 |
| 主进程 → 配置文件 | 原子写成功 | 写失败 → 本次生效 + 托盘提示 | 磁盘只读 → 仅内存配置 | 并发写 → 串行队列 | 下次启动重试 |
| 状态文件 → 边车 | 读到新版本 | 解析失败 → 重试 3 次 | 连续失败 → 服务不可用 | 心跳过期 → 立即判离线 | 3×20ms 重试 |
| 边车 → MCP 客户端 | 正常返回 | 参数非法 → 明确错误 | 客户端断开 → 清理等待 | 并发等待 → 全部唤醒 | 默认 30s，上限 300s |
| 托盘 → 主进程 | 菜单动作生效 | 托盘不可用 → 其他入口可用 | 系统不支持托盘 → 降级 | 重复点击退出 → 幂等 | 无 |
| 快捷键 → 主进程 | 置 100 | 冲突 → 保留旧值 + 提示 | 注册器不可用 → 其他方式 | 已在 100 → 重播动画 | 无 |
| 单实例 → 已有实例 | 唤起 | 已有实例无响应 → 气泡 + 强制启动项，用户确认后接管 | 锁文件异常 → 启动新实例 | 并发启动 → 只留一个 | 5s 探测 |

### 9.2 错误码总表

| 错误码 | 触发条件 | 反馈通道 | 用户可见反馈 | 调用方策略 |
|--------|---------|---------|-------------|-----------|
| `STATE_WRITE_FAILED` | 状态文件写盘失败 | 托盘优先，底栏兜底 | 托盘气泡一次；托盘不可用则底栏 2.5s | 下次变化重试 |
| `CONFIG_WRITE_FAILED` | 配置文件写盘失败 | 托盘优先，底栏兜底 | 托盘气泡一次；本次配置仍生效 | 下次启动重试 |
| `CONFIG_CORRUPT` | 配置损坏 | 无 | 静默回落默认值 | 备份并重建 |
| `STATE_FILE_UNREADABLE` | 状态文件连续读失败 | agent | agent 收到错误 | 边车重试 3 次后报错 |
| `MOOD_SERVICE_UNAVAILABLE` | 心跳缺失 / `running=false` / 超过 5s | agent | agent 收到错误 | 提示启动挂件 |
| `INVALID_ARGUMENT` | 参数类型错误（数值越界一律钳制） | agent | agent 收到参数错误 | 修正参数重试 |
| `HOTKEY_CONFLICT` | 注册失败 | 设置面板 + 托盘 | 面板红字 + 托盘标注 | 保留旧值 |
| `HOTKEY_INVALID` | 无修饰键/仅修饰键 | 设置面板 | 面板红字 | 不注册 |
| `HOTKEY_UNAVAILABLE` | 注册器不可用 | 设置面板 + 托盘 | 保存禁用并提示"快捷键服务不可用" | 保留旧值，其他入口继续 |
| `TRAY_UNAVAILABLE` | 托盘注册失败 | 底栏 | 首次启动底栏 4s | 其他入口继续 |
| `TRANSPARENCY_UNSUPPORTED` | 透明合成失败 | 无 | 静默切不透明底板 | 继续运行 |
| `POSITION_OUT_OF_SCREEN` | 坐标不在任何屏幕 | 无 | 静默回落右下角 | 保存新坐标 |
| `WINDOW_CREATE_FAILED` | 窗口创建异常 | 托盘优先，日志兜底 | 托盘气泡；托盘不可用写日志 | 重试显示 |
| `INSTANCE_UNRESPONSIVE` | 已有实例 5s 无响应 | 托盘 | 气泡 + "强制启动新实例" | 用户确认后接管 |
| `MCP_DISCONNECTED` | 等待中客户端断开 | agent | agent 收到连接错误 | 清理等待 |

> 提示去重责任：`STATE_WRITE_FAILED`、`CONFIG_WRITE_FAILED`、`TRAY_UNAVAILABLE`、`WINDOW_CREATE_FAILED` 10 分钟内不重复；`HOTKEY_CONFLICT/INVALID/UNAVAILABLE` 持续显示、不计入去重；`CONFIG_CORRUPT`、`TRANSPARENCY_UNSUPPORTED`、`POSITION_OUT_OF_SCREEN` 静默不提示；`INSTANCE_UNRESPONSIVE` 每次会话一次。底栏由 SYS-MOD-006 计数、托盘由 SYS-MOD-007 计数，两个通道各自计时。

### 9.3 降级序列
1. 透明失败 → 不透明底板（功能不减）。
2. 托盘失败 → 挂件与快捷键继续（丢失菜单入口）。
3. 快捷键冲突 → 保留旧值（丢失新组合）。
4. 写盘失败 → 仅内存运行（重启丢最后状态）。
5. 边车不可用 → 挂件继续，agent 收到明确错误。

---

## 10. 安全与隐私

| 项 | 设计 |
|----|------|
| 进程隔离 | `contextIsolation: true`、`nodeIntegration: false`、`sandbox: true`；preload 只暴露 §6.1 白名单 |
| 内容安全 | 不加载远程内容；CSP `default-src 'self'`；无外链字体与图片 |
| 网络 | 不监听端口、不发 HTTP/DNS 请求；MCP 走 stdio |
| 数据 | 只存怒气值、位置、档位、快捷键、可见性、最近 100 条变化、心跳时间戳与运行标记；不含身份、屏幕内容、按键内容 |
| 权限 | 不需要管理员权限；不使用键盘钩子；只注册一个全局快捷键 |
| 日志 | `%APPDATA%\用户彻底怒了\logs\main.log`，单文件 1MB 轮转；不记录用户输入 |
| MCP | 只读三工具；无写入、无文件读取、无命令执行 |

---

## 11. 性能预算

| 环节 | 预算 | 保障 |
|------|------|------|
| 输入到本地视觉反馈 | ≤16ms（1 帧） | 渲染进程先本地更新，不等主进程 |
| IPC 往返 | ≤5ms | 同进程内序列化小对象 |
| 状态变更 | ≤1ms | 纯内存计算 |
| 落盘 | ≤10ms 合并 + ≤10ms 写 | 原子写 + 写队列 |
| 边车感知 | ≤50ms（watch 通常 <10ms，50ms 轮询兜底） | fs.watch + 轮询 |
| MCP 响应 | ≤20ms | 只解析状态文件，无网络 |
| 端到端（操作 → agent 可读） | 最坏 ≤96ms（验收 ≤100ms）；典型约 30ms | 5+1+10+10+50+20 叠加 |
| 启动到可见 | ≤3s | 窗口先建后加载，非激活显示 |
| 空闲 CPU | <1% | 无操作时动画降频，扫描线静态 |
| 内存 | <150MB | 单窗口、无 DevTools、限制缓存 |

---

## 12. 部署与运行

| 项目 | 内容 |
|------|------|
| 运行方式 | `npm install` → `npm run dev`（开发）/ `npm run start`（构建后） |
| 数据目录 | `%APPDATA%\用户彻底怒了\`（`state.json`、`heartbeat.json`、`config.json`、`logs\`） |
| MCP 启动 | 客户端配置 `command: node`，`args: ["<项目绝对路径>\\dist\\mcp\\server.js"]` |
| MCP 配置片段 | 见下 |
| 退出 | 托盘"退出"；退出前 flush 状态 |
| 卸载 | 关闭程序后删除目录即可，无注册表残留（除快捷键由系统自动清理） |

> 版本核实：Electron 43（2026-06 发布）、@modelcontextprotocol/sdk 1.32.2、Node 24.11.1 已于 2026-12-02 通过官方发布页与 npm 核实；首个实施阶段 PH-001（方案 §3.8）再用 `npm view electron version`、`npm view @modelcontextprotocol/sdk version` 复核一次。

**MCP 配置片段（接口契约）**：

```json
{
  "mcpServers": {
    "doom-meter": {
      "command": "node",
      "args": ["<项目绝对路径>\\dist\\mcp\\server.js"]
    }
  }
}
```

> 构建产物目录：`dist/main/`（主进程）、`dist/renderer/`（渲染）、`dist/preload/`（桥接）、`dist/mcp/server.js`（边车）。边车是独立 Node 入口，不需要 Electron 运行时。

---

## 13. 功能-模块矩阵（FP-002）

| 功能ID | 承载模块 | 交付说明 |
|--------|---------|---------|
| FEAT-001 | SYS-MOD-001 窗口壳 | 创建/置顶/透明/非激活显示 |
| FEAT-002 | SYS-MOD-004 像素脸 + SYS-MOD-002 状态中枢 | 档位与表情数据 |
| FEAT-003 | SYS-MOD-004 像素脸 | 档内动效参数 |
| FEAT-004 | SYS-MOD-006 底栏与提示 | 读数、归零入口 |
| FEAT-005 | SYS-MOD-001 + SYS-MOD-005 + SYS-MOD-010 | 拖动、坐标、持久化 |
| FEAT-006 | SYS-MOD-005 + SYS-MOD-002 + SYS-MOD-011 | 滑条、状态、落盘 |
| FEAT-007 | SYS-MOD-005 + SYS-MOD-002 | 滚轮/键盘 |
| FEAT-008 | SYS-MOD-005 + SYS-MOD-004 + SYS-MOD-002 | 点击、受击、状态 |
| FEAT-009 | SYS-MOD-008 + SYS-MOD-002 | 快捷键置 100 |
| FEAT-010 | SYS-MOD-006 + SYS-MOD-007 + SYS-MOD-002 | 双入口归零 |
| FEAT-011 | SYS-MOD-003 + SYS-MOD-002 | 冷却结算 |
| FEAT-012 | SYS-MOD-007 + SYS-MOD-010 + SYS-MOD-003 | 档位切换与持久化 |
| FEAT-013 | SYS-MOD-012 边车 | get_mood |
| FEAT-014 | SYS-MOD-012 + SYS-MOD-013 | 等待与唤醒 |
| FEAT-015 | SYS-MOD-012 + SYS-MOD-014 | 历史查询 |
| FEAT-016 | SYS-MOD-007 托盘 | 菜单与路由 |
| FEAT-017 | SYS-MOD-001 + SYS-MOD-007 | 显示/隐藏 |
| FEAT-018 | SYS-MOD-009 单实例 | 锁与唤起 |
| FEAT-019 | SYS-MOD-010 + SYS-MOD-011 | 配置/状态持久化 |
| FEAT-020 | SYS-MOD-008 + SYS-MOD-001 | 快捷键设置面板 |

**覆盖结论**：20/20 功能有承载模块，无游离功能。

---

## 14. UI ↔ 契约对齐（SC-002）

| UI 元素 | 系统字段 | 生产者 | 消费点 | 对齐 |
|---------|---------|--------|--------|------|
| 脸部表情/档位色 | `tier` | MoodStore | FaceRenderer | ✔ |
| 底栏数字 | `anger` | MoodStore | HoverBar/PixelNumber | ✔ |
| 档位标签 | `tierLabel` | MoodStore | HoverBar | ✔ |
| 滑条高度 | `anger` | MoodStore | InputController/VerticalSlider | ✔ |
| Toast 文案 | `code` / `message` | 主进程错误路由 | HoverBar/Toast | ✔ |
| 托盘勾选 | `decayMode`、`visible` | ConfigStore | TrayController | ✔ |
| 设置面板当前值 | `hotkey` | ConfigStore | HotkeySettings | ✔ |
| 冷却下沉 | `anger`（数值变化驱动） | DecayScheduler/MoodStore | FaceRenderer/HoverBar | ✔ |
| agent 快照 | `version/updatedAt/idleSeconds/trend` | MoodStore | McpSidecar | 仅 agent 消费，UI 不渲染（已在 UI §10.1 显式排除） |

**反向核对**：系统每个对外字段都能找到 UI 或 agent 消费点；无"产出了但没人用"的字段。

---

## 15. 验证记录

> 表内 A1/A2/A3、B2…B7、C1/C2、D1/D2、E1/E3 为第 1 轮独立验证报告的检查项编号，用于追溯。

| 验证维度 | 结果 | 说明 |
|---------|------|------|
| 架构要素完整性（WF-LEAN） | 通过 | 分层/技术栈、模块边界、接口契约三章齐备（A1/A2/A3） |
| 子系统职责与边界 | 通过 | 6 个子系统无重叠，模块-子系统映射已补（D1） |
| 模块消费者存在性（SC-003） | 通过 | 14 个模块全部有消费者（B3） |
| 跨模块失败覆盖（SC-004） | 通过 | 8 条契约四类场景，含配置文件（B4） |
| UI ↔ 契约双向对齐（SC-002） | 通过 | 错误码统一为 15 个并与 UI §10.2 一一对应（B2/E3） |
| 数据流完整性 | 通过 | 变化/启动（含 visible 分支）/冷却/等待四条路径（D2） |
| 功能-模块覆盖（FP-002/003） | 通过 | 20/20（C1/C2） |
| 无技术债 stub（SC-007） | 通过 | 无 stub 规划（B7） |
| 字段命名一致性 | 通过 | 进程内 camelCase，MCP 对外 snake_case 映射已声明（E1） |
| 独立子 Agent 验证（第 1 轮，2026-12-02 16:20:00） | 不通过 → 已修 | PASS 10 / WARN 11 / FAIL 4：错误码与 UI 不一致、字段 camelCase 与需求 snake_case 冲突、主控台账滞后；另 18 条 WARN |
| 第 1 轮修复（2026-12-02 16:22:14） | 已修复 | ①错误码统一并同步 UI（第 2 轮补 HOTKEY_UNAVAILABLE 后为 15 个）；②补 MCP 线格式 snake_case 映射；③心跳拆为 heartbeat.json、退出 `running=false` 立即失效；④状态文件去掉 decayMode/heartbeatAt；⑤补配置失败矩阵与 CONFIG_WRITE_FAILED；⑥补 visible 启动分支；⑦补冷却速率表与两张状态机；⑧补快捷键设置 IPC；⑨依赖方向、拖动/冷却职责、构建产物、延迟预算与参数语义修正；⑩主控台账同步 |
| 独立子 Agent 验证（第 2 轮，2026-12-02 16:24:30） | 不通过 → 已修 | 1 项 FAIL：第 1 轮修复后仍有"心跳与状态同一次原子写"的旧表述；另 6 条 WARN：数据目录漏 heartbeat、§5.4 悬空引用、验证编号无定义、文档未升版、三入口/四入口、端到端预算叠加超 100ms |
| 第 2 轮修复（2026-12-02 16:26:00） | 已修复 | ①统一心跳独立写；②数据目录补 heartbeat.json；③修正 §5.4 指向；④文档升 v1.1.0；⑤四入口与 Vite 版本口径；⑥写队列改 10ms、端到端最坏 96ms；⑦补 HOTKEY_UNAVAILABLE 与 I1→F1 |
| 独立子 Agent 验证（第 3 轮，2026-12-02 16:29:00） | 通过（收尾中） | 心跳、15 错误码、96ms 预算、依赖图、冷却状态机、部署四入口均闭合；剩 3 项收尾：交叉引用 §7.3→§6.5、重试次数 1 次/3 次冲突、14→15 变更记录与台账同步 |
| 第 3 轮收尾修复（2026-12-02 16:32:00） | 已修复 | 交叉引用改 §6.5；§6.2/§8.3/§6.5/§9.1/§9.2 重试统一 3×20ms；§15 补 14→15 变更说明；数据目录与安全清单补 heartbeat；UI §10.1 区分 camelCase/snake_case；PH-001 补定义 |
| 独立子 Agent 验证（第 4 轮，2026-12-02 16:33:00） | 通过 | 3 项硬伤闭合；剩余 2 项机械收尾已修：§9.1 重试 1 次→3 次；文档升 v1.1.1 并补第 3/4 轮台账 |
| 回溯修订（2026-12-02 20:25:00） | 已修订 | §6.1 新增 `commitSlider` 通道；滑条拖动实时更新、松手提交一条汇总历史；版本升 v1.1.2；传播到代码设计 |
