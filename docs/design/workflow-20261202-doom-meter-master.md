# 项目设计主控文档 - DOOM METER（doom-meter）

## 文档信息
| 项目 | 内容 |
|------|------|
| 工作流类型 | WF-LEAN（精简商用工作流） |
| 创建日期 | 2026-12-02 15:22:34 |
| 最后更新 | 2026-12-04（Rust 原生版交付，与 Electron 版并存） |
| 当前阶段 | Rust 原生版功能与性能验收完成；Electron 旧版保留对照，待用户确认后替换 |
| 当前门禁 | G8 ✔ / 交付完成；Rust 重写验收通过（127 单测 + 35 项端到端） |

> 文件名使用 ASCII（`-master.md`）以避免 Windows 下中文路径被脚本误处理；文档标题仍为中文。

## 项目画像
| 维度 | 判定 | 信号 |
|------|------|------|
| 功能规模 | 简单（1 项复杂信号） | 需求 17 条；功能设计拆为 20 条原子功能、5 个模块、单窗口；复杂信号 1 项（>10 功能），按路由规则 ≤1 仍为 WF-LEAN |
| 技术面 | 简单 | 单机单应用，单一 UI 技术栈 + 本地 MCP 进程 |
| 质量属性 | 简单 | 无并发/合规要求；核心质量目标是低占用、不抢焦点、状态新鲜 |
| 基线状态 | 全新 | 工作区 `e:\AIcoding\littlething` 为空，从零开始 |

## 工作流路由记录
| 时间 | 判定 | 用户选择 | 理由 |
|------|------|----------|------|
| 2026-12-02 15:22:34 | 复杂信号 1 项（功能数量 >10；技术面/质量属性简单；基线全新），按 ≤1 判 WF-LEAN | WF-LEAN | 用户确认走精简商用工作流 |

## 阶段状态台账
| 阶段 | 载体 | 状态 | 产物路径 | 定稿时间戳 | 门禁 |
|------|------|------|---------|-----------|------|
| S0 需求 | 需求整理模式 | 已定稿 | `docs/design/requirement-design-20261202-doom-meter.md` | 2026-12-02 15:33:00（G1 用户批准） | G1 ✔ |
| S1 功能 | 功能设计 | 已定稿 | `docs/design/feature-design-20261202-doom-meter.md` | 2026-12-02 15:37:42（G2 用户批准） | G2 ✔ |
| S2 方案 | 方案设计 | 已定稿 | `docs/design/solution-design-20261202-doom-meter.md` | 2026-12-02 15:43:08（G3 用户批准） | G3 ✔ |
| S3-T 技术轨 | 系统设计（吸收架构要素） | 已定稿 | `docs/design/system-design-20261202-doom-meter.md` | 2026-12-02 16:35:00（G4-T 用户批准） | G4-T ✔ |
| S3-X 体验轨 | 交互→UI | 已定稿 | `docs/design/interaction-design-20261202-doom-meter.md`、`docs/design/ui-design-20261202-doom-meter.md` | 2026-12-02 16:10:30（G4-X1/X2 用户批准） | G4-X1 ✔ / G4-X2 ✔ |
| 汇合 | 对齐检查 | 已通过 | 本文件 §对齐检查记录 | 2026-12-02 20:04:30 | G4 ✔ |
| S4 代码 | 代码设计 | 已定稿 | `docs/design/code-design-20261202-doom-meter.md` | 2026-12-02 20:30:00（G6 用户批准） | G6 ✔ |
| S5 任务 | 任务规划模式 | 已定稿 | `docs/task-plans/Plan-20261202-总规划.md` + 阶段一～四 | 2026-12-02 20:41:49（G7 用户批准） | G7 ✔ |
| S6 测试 | 测试设计模式 | 已定稿（测试就绪） | `docs/test/test-design-fractal-20261202.md` | 2026-12-02 21:12:00（G8 对齐通过） | G8 ✔ |

## 对齐检查记录（双轨汇合）
| 检查项 | 结果 | 问题与修复记录 |
|--------|------|---------------|
| UI页面↔接口契约双向对齐 | PASS | 修正 `source=decay` 伪字段、移除 UI hover 的 version 依赖、补 CONFIG_WRITE_FAILED 底栏兜底与托盘气泡归属、托盘左键与"强制启动新实例"入口、托盘图标脉冲归属 |
| 交互流程↔系统状态机一致 | PASS | 补快捷键注册 UNAVAILABLE 状态与恢复边；统一边车可用性状态机（FAILED→UNAVAILABLE 可恢复）；修正冷却 WAITING 自循环 |
| 双轨功能覆盖联合完整 | PASS | UI 20/20、系统 20/20、交互 20/20，三轨编号一致 |
| 基础设施先行落地 | PASS | 设置面板窗口归属 SYS-MOD-001；快捷键捕获期挂起/恢复归 SYS-MOD-008；错误去重归 SYS-MOD-006/007 |

## 回溯记录台账
| 时间 | 源头设计 | 变更内容 | 传播范围 | 重验门禁 |
|------|---------|---------|---------|---------|
| 2026-12-02 16:06:19 | 功能设计 FEAT-005 规格卡 | 拖动入口由"挂件空白区域"明确为"顶部 24px 握条"（头像点击已绑定加压，拖动区必须独立）；同步功能 §7.2 交互状态机 | 交互 IA-05 与拖动路径、UI 握条规格与 180×260 布局、方案 §3.4.1 拖动描述 | G2 重验（范围未变）；交互第 3 轮、UI 第 4 轮复核通过 |
| 2026-12-02 16:22:14 | 功能设计 §7.4 MCP 状态机 | 失败判据由"端口/进程异常"改为"stdio 进程异常 / 心跳缺失"（stdio 无监听端口） | 系统设计 §6.4/§6.5 与边车状态机 | G2 重验（实现事实修正，范围未变） |
| 2026-12-02 20:04:30 | 功能设计 §7.4 服务可用性状态机 | FAILED 改为 UNAVAILABLE，并补心跳恢复边（READY↔UNAVAILABLE） | 系统 §8.6 边车状态机、交互 §7.5 等待状态机、UI 错误映射 | G2 重验（状态语义修正，范围未变） |
| 2026-12-02 20:04:30 | 功能设计 §7.3 冷却状态机 | WAITING 在用户操作下自循环重置计时，仅在值=0 时回 FRESH | 系统 §8.6 冷却状态机、交互 SCN-011 与 FEAT-011 | G2 重验（状态语义修正，范围未变） |
| 2026-12-02 20:25:00 | 系统设计 §6.1 IPC 契约 | 新增 `commitSlider` 通道：滑条拖动实时更新，松手提交一条汇总历史 | 代码设计 DoomMeterApi/IPC/MoodStore/InputRouter；功能 FEAT-006 历史规则未变 | G4-T/G5 重验（契约新增，范围未变） |
| 2026-12-02 21:06:27 | 系统设计 §9.2 | 去重口径细化为四类：10 分钟、持续显示、静默、每次会话一次 | 代码设计 §9.2、测试 TC-033 | G4-T 重验（表述收紧，范围未变） |
| 2026-12-02 21:06:27 | 任务计划任务 1 | 补 `test:integration`、`test:e2e`、`test:mcp` 三个脚本与 Vitest/Playwright/MCP 客户端 | 测试设计 §2、§7 | G7 重验（测试基础设施补充，任务范围未变） |
| 2026-12-02 | 交付命名对齐 | 应用显示名、MCP 服务名、数据目录统一为「用户彻底怒了」；npm 包名 `doom-meter` 因不支持中文保留为技术标识 | 系统 §6.2/§6.3/§9.3/§12、代码 §9.3、阶段一任务 3、测试设计 §2、README | 实现期变更，交付复验通过 |
| 2026-12-02 | 交付后体验调整 | 默认冷却改为 step 档：空闲 5 秒后每 5 秒 -1，历史按 60 秒合并；托盘子菜单新增该档，指数档保留 | 需求 UC-004/BR-002/AC-008/REQ-003-01/02、系统 §6.3/§7.4、UI §7.10、测试 TC-024、README | 实现与单测复验通过 |
| 2026-12-02 | 交付后推送语义调整 | 去掉 instructions 里的档位行为建议（agent 自行判断）；新增 `mood://current` 资源订阅，只在用户操作时推送；`wait_for_mood_change` 忽略自动冷却；状态文件新增 `lastChangeSource`、`lastUserChangeVersion` | 需求 AC-010、系统 §6.2/§6.4、README、MCP 集成测试 | 集成/E2E 复验通过 |
| 2026-12-02 | 交付后工具化 | 新增 Rust 一键配置工具 `doom-meter-setup.exe`：交互选择 Trae CN / Trae 国际版（或 `--agent`），合并对应客户端 `mcp.json`、安装全局 `UserPromptSubmit` Hook、卸载与状态检查，写前自动备份 | README、`tools/doom-meter-setup`、`scripts/mood-hook.mjs` | 两个客户端的 install / uninstall / status / 交互选择全流程实测通过 |
| 2026-12-03 | 交付后工具化（GUI） | 安装器拆为 `lib.rs`（共享逻辑，日志回调）+ `main.rs`（CLI）+ `bin/gui.rs`（eframe/egui 深色界面）：三选一客户端卡片带检测徽标、Hook 范围、项目路径自动检测、安装/卸载/检查状态与滚动日志；CLI 交互菜单补「3) 两者」；`merge_hook` 改为按脚本路径去重，使「两者 + 只当前项目」可共存两条 Hook | README、`tools/doom-meter-setup/src/*`、`tools/doom-meter-setup-gui.exe` | CLI `status` 回归通过；隔离 `APPDATA`/`USERPROFILE` 下 GUI 点击「安装」写出的 `mcp.json` / `hooks.json` / `mood-hook.mjs` 路径与内容核对一致，卡片状态同步更新 |
| 2026-12-03 | 交付后 GUI 升级为启动器 | GUI 增加「启动」：直接用 `node_modules\electron\dist\electron.exe` 运行已构建 `dist`，头部按心跳每 0.9s 显示「运行中 · 怒气/档位」；「卸载」改为卸载全部（确认框 → 按 electron.exe 路径结束挂件进程 → 删除数据目录 → 移除两个客户端配置）；`status` 支持显式项目路径 | README、`tools/doom-meter-setup/src/lib.rs`、`bin/gui.rs` | 真实环境冷启动：0→3 个 electron 进程、心跳 `running:true`、界面显示「挂件运行中 · 0 冷静」；隔离环境下卸载后进程归零、沙箱数据目录清空、`mcpServers` 与 `hooks` 条目移除，真实数据目录与项目 `hooks.json` 未被触碰 |
| 2026-12-03 | 交付后 Hook 推送扩展 | Hook 由仅 `UserPromptSubmit` 扩为 `SessionStart` / `UserPromptSubmit` / `PostToolUse` 三事件；新增待推送队列：应用侧每次人工操作写一个 `pending/<时间戳>-<pid>-<序号>.json`（含 `at`、`anger`、`source`），hook 侧按文件 rename 领取 → 注入「时间戳 + 怒气」→ 删除；`Stop` / `Notification` 不参与（前者用于拦截结束，后者忽略 stdout）；顺带修复窗口保存位置只露出一部分时不回落的问题，改为拉回最近屏幕可视区 | README、`scripts/mood-hook.mjs`、`src/main/infra/pending-queue.ts`、`src/main/app-context.ts`、`src/main/mood/mood-store.ts`、`src/main/window-shell.ts`、`tools/doom-meter-setup` | 单元/集成 113 条、E2E 20 条全通过；实测点击头像生成队列文件，PostToolUse 模拟输出 JSON 且队列清空，SessionStart 输出纯文本两条记录，未知事件不消费队列；重启挂件后位置由 y=595 拉回 y=412 并完整可见 |
| 2026-12-03 | 交付后新增 dsh 支持 | 安装器支持 DeepSeek Harness：MCP 写入 `%USERPROFILE%\.dsh\cordis.patch.yml` 的受管块（插件 `@deepseek-ai/dsh-mcp-client`，`serverName: doom-meter`）；上下文注入改为 dsh 原生 cordis 插件 `doom-meter-dsh`（`agent/pre-step` 瀑布追加 sourced user 消息），插件包铺到 `.dsh\doom-meter\plugin\`，由安装器打印在 dsh 内安装的步骤；GUI 改为三卡多选，CLI 增加 `--agent dsh`、`both`、`all` | README、`tools/dsh-plugin`、`tools/doom-meter-setup/src/lib.rs`、`src/main.rs`、`src/bin/gui.rs` | 插件逻辑用假 Host 上下文 6 组断言通过；`npx @deepseek-ai/dsh plugin --profile desktop` 经实测被官方拒绝（desktop 只允许应用自己管理），故改为“铺包 + 应用内安装”；真实环境已铺包并清掉早期手工挂法，`status` 显示「注入插件：未安装（插件包已就绪）」 |

| 2026-12-03 | 运行效率优化：Electron → Rust | 用户确认「原生 Win32 + Direct2D」「并存，验收后替换」。新增 `app-rust/`：model/state/config/pending/face 与 TS 逐项对齐；MCP 边车同 exe `--mcp`；窗口改为分层窗口 + 纯软件预乘 BGRA（D2D 实测常驻约 58MB 后弃用）；背景层缓存 + 场景键/帧哈希跳过无效重绘；原生快捷键设置面板；安装器启动优先 Rust、停止同时清理两版进程 | README、`app-rust/`、`tools/doom-meter-setup`、`tools/doom-meter-setup*.exe` | 127 条 lib 测试 + 3 条 bin 测试通过；窗口交互 17/17、托盘 9/9、MCP 17/17、真实数据兼容 9/9（TS `StateReader` 可解析 Rust 写出的 state）；首帧 86–141ms、私有内存 2.5MB、工作集 13.4MB、空闲单核 0.156%（24 线程总 0.007%）。修复：`WM_MOUSELEAVE` 缺导入导致 match 通配吞消息、文字表面复用导致居中错位、`over()` alpha 计算、非 step 档首次冷却误用 5s、设置窗口越界 |
| 2026-12-04 | Rust 版收尾 | 移除开发期性能剖析代码；`cargo fmt`、`cargo clippy --all-targets` 无警告；README 更新 Rust 启动、MCP 配置、测试、目录与实测数据 | README、`app-rust/src/*` | `cargo test` 全绿；release 构建通过；设置面板实测改热键为 Ctrl+Alt+Shift+F9、保存关闭、新热键拉满 100 |

## 交付物清单
| 交付物 | 状态 | 路径 |
|--------|------|------|
| 需求规格说明书 | 已定稿 | `docs/design/requirement-design-20261202-doom-meter.md` |
| 功能规格说明书 | 已定稿（含 FEAT-005 回溯修订） | `docs/design/feature-design-20261202-doom-meter.md` |
| 系统设计文档（含架构要素） | 已定稿 | `docs/design/system-design-20261202-doom-meter.md` |
| 交互设计文档 | 已定稿 | `docs/design/interaction-design-20261202-doom-meter.md` |
| UI设计文档 | 已定稿 | `docs/design/ui-design-20261202-doom-meter.md` |
| 代码设计文档 | 已定稿 | `docs/design/code-design-20261202-doom-meter.md` |
| 任务计划文档群 | 已定稿（37 项全部完成） | `docs/task-plans/Plan-20261202-总规划.md`、`Plan-20261202-阶段一.md`～`阶段四.md` |
| 测试用例集 | 已定稿 | `docs/test/test-design-fractal-20261202.md` |
| 可运行程序 | 已交付 | `dist/`（Electron 旧版）；`app-rust/target/release/doom-meter.exe`（Rust 原生版，含 `--mcp`） |
| 配置工具（CLI + GUI） | 已交付（启动优先 Rust） | `tools/doom-meter-setup.exe`、`tools/doom-meter-setup-gui.exe`（源码 `tools/doom-meter-setup`） |
| 使用说明 | 已交付 | `README.md` |

## 工作流级决策记录
| 序号 | 时间戳 | 决策点 | 方案A | 方案B | 方案C | 用户选择 | 选择理由 |
|------|--------|--------|-------|-------|-------|----------|----------|
| W-01 | 2026-12-02 15:22:34 | 工作流类型 | WF-COMPLETE | WF-LEAN | WF-INCREMENT | WF-LEAN | 单窗口小工具，复杂信号 1 项（功能数），按 ≤1 判 WF-LEAN |
| W-02 | 2026-12-02 15:23:50 | 设计深度 | 精简商用工作流 | 轻量设计 | 极简冲刺 | 精简商用工作流 | 要求完整设计流程，设计文档可指导编码 |
| W-03 | 2026-12-02 15:23:50 | 愤怒值表达 | 连续滑杆+五档变脸 | 经典五档吸附 | 三档情绪+滑杆 | 连续滑杆+五档变脸 | 兼顾精确值与戏剧感 |
| W-04 | 2026-12-02 15:23:50 | agent 读取方式 | JSON 文件+本地 HTTP | 仅 JSON 文件 | MCP Server | MCP Server | 接入规范，任何 MCP 客户端可调用 |
| W-05 | 2026-12-02 15:23:50 | 头像素材路线 | 代码像素重绘 | 经典 Doom 原版素材 | AI 生成表情组图 | 代码像素重绘 | 可控、可动画、无版权风险 |
| W-06 | 2026-12-02 15:25:20 | 愤怒语义 | 对 agent 表现打分 | 泛指当下心情 | 两者可切换 | 泛指当下心情，agent 自行判断 | 用户原话："泛指当下心情，agent自己判断。" |
| W-07 | 2026-12-02 15:25:20 | 挂件形态 | 极简挂件 | 带仪表读数 | Doom HUD 状态栏 | 极简挂件 | 尽量不挡视线 |
| W-08 | 2026-12-02 15:25:20 | 衰减机制 | 自然冷却+一键归零 | 不冷却 | 分档加速冷却 | 自然冷却+一键归零 | 保证 agent 读到的情绪新鲜 |
| W-09 | 2026-12-02 15:25:20 | 附加交互 | 点击头像加压 | 滚轮与方向键微调 | 全局快捷键拉满 | 前三项全选（不做音效） | 用户多选结果 |

## 验证台账
| 阶段 | 轮次 | 时间 | 结果 |
|------|------|------|------|
| S0 需求 | 第 1 轮 | 2026-12-02 15:27:40 | 53 项：PASS 44 / WARN 9 / FAIL 0 |
| S0 需求 | WARN 修复 | 2026-12-02 15:28:10 | 补测试数据总表、需求→决策追溯、多选拆分说明 |
| S0 需求 | 第 2 轮 | 2026-12-02 15:28:56 | 3 项复核全 PASS，无新增问题 |
| S1 功能 | 第 1 轮 | 2026-12-02 15:36:46 | FD-001～012 无 FAIL；3 项 WARN（下游列待回填属预期） |
| S2 方案 | 第 1 轮 | 2026-12-02 15:40:50 | PASS 28 / WARN 8 / FAIL 4 |
| S2 方案 | 修复 + 第 2 轮 | 2026-12-02 15:41:32 | 4 项 FAIL 全闭合，通过 |
| S3-X 交互 | 第 1 轮 | 2026-12-02 15:52:48 | PASS 11 / WARN 11 / FAIL 0 |
| S3-X 交互 | 第 2 轮 | 2026-12-02 15:59:21 | FAIL 5（状态机不可达、时序冲突等） |
| S3-X 交互 | 修复 + 第 3 轮 | 2026-12-02 16:03:57 | 通过 |
| S3-X UI | 第 1 轮 | 2026-12-02 15:52:48 | 68 PASS / 12 WARN / 列 3 FAIL |
| S3-X UI | 第 2 轮 | 2026-12-02 15:58:20 | 4 PASS / 7 FAIL（布局越界、对比度等） |
| S3-X UI | 第 3 轮 | 2026-12-02 16:03:10 | 通过（2 项几何待收尾） |
| S3-X UI | 修复 + 第 4 轮 | 2026-12-02 16:06:19 | 通过 |
| S3-T 系统 | 第 1 轮 | 2026-12-02 16:20:00 | PASS 10 / WARN 11 / FAIL 4（错误码、字段命名、台账同步） |
| S3-T 系统 | 修复 + 第 2 轮 | 2026-12-02 16:24:30 | 1 项 FAIL（心跳旧表述）+ 6 WARN |
| S3-T 系统 | 修复 + 第 3 轮 | 2026-12-02 16:29:00 | 主体闭合；3 项收尾（交叉引用、重试次数、变更记录） |
| S3-T 系统 | 收尾 + 第 4 轮 | 2026-12-02 16:33:00 | 通过 |
| G4 汇合 | 独立对齐检查 | 2026-12-02 20:04:30 | 初检 1/2/4 项 FAIL；修复 source、version、托盘入口、快捷键不可用、设置面板归属等 9 项后四项 PASS |
| S4 代码 | 第 1 轮 | 2026-12-02 20:26:00 | PASS 6 / WARN 10 / FAIL 3（缺状态读取、滑条历史语义、悬空符号） |
| S4 代码 | 修复 + 第 2 轮 | 2026-12-02 20:30:00 | 3 项 FAIL 全闭合，通过 |
| S5 任务 | 第 1 轮 | 2026-12-02 20:41:49 | PASS 8 / WARN 8 / FAIL 0（FEAT-013/015 来源缺失、阶段顺序、图/表不一致等） |
| S5 任务 | 修复 + 第 2 轮 | 2026-12-02 20:41:49 | 8 条 WARN 全闭合，MCP 支线补 T23→T27，通过 |
| S6 测试 | 第 1 轮 | 2026-12-02 21:06:27 | PASS 5 / WARN 8 / FAIL 0（错误码构造、等待参数、阶段归属等） |
| S6 测试 | 修复 + 第 2 轮 | 2026-12-02 21:12:00 | 8 条 WARN 全闭合；补故障注入开关、47 条用例可执行 |
| G8 测试就绪 | 对齐检查 | 2026-12-02 21:12:00 | 16/16 AC、20/20 FEAT、15/15 错误码；与四阶段任务一一对应，就绪 |
| 编程交付 | 构建与类型 | 2026-12-02 | `npm run typecheck` 通过；`npm run build` 产出 main/preload/renderer/settings/mcp 四类入口 |
| 编程交付 | 单元 + 集成 | 2026-12-02 | Vitest 13 个文件 95 条用例全部通过（含 MCP 边车、配置/状态桥、等待中枢） |
| 编程交付 | E2E | 2026-12-02 | Playwright 20 条全部通过（窗口、单实例、托盘降级、拖动、滑条、点击、滚轮、底栏、设置面板、真实 MCP 联调） |
| 编程交付 | 性能实测 | 2026-12-02 | 启动可见 0.78–0.86s；空闲 CPU 0.52%；私有内存 161MB / 工作集 272MB（略超 150MB 预算）；操作到 agent 可读 17–48ms；等待唤醒 49–67ms |
| 编程交付 | 冷却实测 | 2026-12-02 | 80 起、标准档、90s 后为 68；`updated_at` 更新而 `last_user_action_at` 不变 |
| 编程交付 | 全局快捷键实测 | 2026-12-02 | OS 级按键注入触发 `Ctrl+Alt+Shift+Z`，怒气置 100，历史 `source=hotkey` |
| 交付遗留 | 待人工确认 | 2026-12-02 | 托盘图标实际点击路径（菜单模板已由单测覆盖）、高 DPI 150%/200% 目视检查 |
