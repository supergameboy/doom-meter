# 用户彻底怒了（DOOM METER）

项目名与应用显示名：**用户彻底怒了**。npm 包名 `doom-meter` 仅作技术标识保留（npm 包名不支持中文）；数据目录与显示名一致。

一个常驻 Windows 桌面的 180×260 极简挂件：Doomguy 像素脸 + 竖向滑条表达 0–100 的怒气值，并把这份情绪通过 MCP 只读接口实时提供给 agent。

## 环境要求

- Windows 10 1809+ / Windows 11
- Rust 1.78+（仅构建时需要），运行时无额外依赖
- 无需管理员权限；不监听端口、不发网络请求

## 安装与运行

预编译版本（无需 Rust）：从 [Releases](https://github.com/supergameboy/doom-meter/releases) 下载 `doom-meter.exe` 直接运行；安装器 `doom-meter-setup-gui.exe` / `doom-meter-setup.exe` 同样在 Release 里。

从源码构建：

```powershell
cd app-rust
cargo build --release
.\target\release\doom-meter.exe
```

无需 Node.js，单个 exe 直接运行；MCP 边车是同一个可执行文件的 `--mcp` 模式。首次启动会在数据目录生成默认配置，并在屏幕右下角显示挂件。

开发与验证：

```powershell
cd app-rust
cargo test --lib        # 134 条单元/协议测试
cargo clippy --all-targets
```

## 使用

| 操作 | 结果 |
|------|------|
| 拖动顶部握条 | 移动挂件，位置自动保存；越界自动回落 |
| 拖动右侧滑条 | 连续调节 0–100；松手写一条汇总历史 |
| 点击滑条任意位置 | 直接跳到该值 |
| 滚轮 / Shift+滚轮 | ±1 / ±5 |
| 滑条获得焦点后方向键 | ±1；Shift 为 ±5；Home=0、End=100 |
| 点击头像 | +5，封顶 100，带受击抖动 |
| `Ctrl+Alt+Shift+Z` | 怒气拉满 100（全局生效，挂件隐藏时托盘图标脉冲） |
| 悬停挂件 | 浮出底栏：像素数字、档位名、归零按钮 |
| 托盘左键 | 显示 / 隐藏挂件 |
| 托盘右键 | 显示/隐藏、归零、冷却速度、快捷键设置…、退出 |
| 冷却 | 默认每 5 秒 -1（空闲 5 秒后开始）；托盘可切 关 / 慢 ×0.95 / 标准 ×0.85 / 快 ×0.70（指数档空闲 30 秒后每分钟结算） |

五档：0–19 冷静、20–39 烦躁、40–59 火大、60–79 暴怒、80–100 核爆。

## 给 agent 用：MCP

边车由 MCP 客户端拉起，只读状态文件，不依赖挂件进程。

客户端配置（把 `<项目绝对路径>` 换成实际路径；用 Release 里的 exe 时把 `command` 换成它的实际路径）：

```json
{
  "mcpServers": {
    "doom-meter": {
      "command": "<项目绝对路径>\\app-rust\\target\\release\\doom-meter.exe",
      "args": ["--mcp"]
    }
  }
}
```

三个工具：

| 工具 | 参数 | 返回 |
|------|------|------|
| `get_mood` | 无 | `anger`、`tier`、`tier_label`、`version`、`updated_at`、`last_user_action_at`、`idle_seconds`、`trend` |
| `wait_for_mood_change` | `after_version?`、`timeout_seconds?`（1–300，默认 30）、`min_delta?`（0–100）、`tier_only?` | 快照 + `timed_out` |
| `get_mood_history` | `limit?`（1–100，默认 20） | `{ events, total }`，时间倒序 |

错误以 `{ "error": { "code", "message" } }` 返回：`MOOD_SERVICE_UNAVAILABLE`（挂件未运行/心跳过期）、`STATE_FILE_UNREADABLE`（状态文件连续读失败）、`INVALID_ARGUMENT`（参数类型错误）、`MCP_DISCONNECTED`（客户端断开）。

边车在 `initialize` 响应里附带服务端 `instructions`：每次收到用户新请求先调用 `get_mood`，具体怎么调整回应由 agent 自行判断；不按档位下发行为建议。`get_mood` 的工具描述也带有同样的「每轮先读」提示。客户端重新连接 MCP 后自动生效，不需要额外的规则文件。

另有一个只读资源 `mood://current`（JSON 快照）。客户端订阅后，只有「用户手动改变怒气」才会收到 `notifications/resources/updated`，自动冷却不推送；`wait_for_mood_change` 同样只响应用户操作，避免每 5 秒的冷却把等待刷醒。

### 让 agent 每轮自动感知（Trae Hook）

MCP 无法强制模型主动调用工具，最稳的办法是 Trae 的 `UserPromptSubmit` Hook。

图形界面（推荐）：从 [Releases](https://github.com/supergameboy/doom-meter/releases) 下载 `doom-meter-setup-gui.exe` 后双击运行。它同时是启动器——安装 Trae / dsh 集成、直接拉起挂件、一键卸载。

```powershell
.\doom-meter-setup-gui.exe        # 深色界面：安装 / 启动 / 卸载 / 检查状态，日志直接显示
```

- 「安装」把配置写到勾选的客户端（可多选：Trae CN / Trae 国际版 / DeepSeek Harness）；「启动」运行 `app-rust\target\release\doom-meter.exe`（需先 `cargo build --release`），挂件已在跑时只聚焦已有窗口。
- 头部实时显示挂件状态（`挂件运行中 · 怒气值 档位`），每 0.9 秒读一次心跳刷新。
- Hook 挂在 `SessionStart`、`UserPromptSubmit`、`PostToolUse` 三个事件上：会话开始、每次发消息、每次工具返回时，把待推送队列里的怒气改动（时间戳 + 数值）注入模型上下文，注入后立即清空队列；`Stop` / `Notification` 不参与（前者用于拦截结束，后者会忽略 stdout）。
- 待推送队列由挂件写入 `%APPDATA%\用户彻底怒了\pending\`，一次人工操作一个文件；hook 用 rename 原子领取，多个事件并发也不会重复推送。
- 「卸载」会先弹确认框，确认后依次：结束挂件进程 → 删除 `%APPDATA%\用户彻底怒了`（配置、怒气历史、日志）→ 移除三个客户端的 MCP / Hook / 脚本。数据删除不可恢复；命令行 `uninstall` 只移除配置，不动数据。

命令行（只处理配置，不启动挂件、不删数据；把 `doom-meter-setup.exe` 换成下载或构建出的实际路径）：

```powershell
.\doom-meter-setup.exe install    # 交互选择 Trae CN / Trae（国际版）/ DeepSeek Harness / 三个全装
.\doom-meter-setup.exe install --agent dsh       # 跳过询问，直接装到 DeepSeek Harness
.\doom-meter-setup.exe status     # 只读检查三个客户端的配置
.\doom-meter-setup.exe launch     # 启动挂件（需已有 app-rust\target\release\doom-meter.exe）
.\doom-meter-setup.exe stop       # 结束本项目启动的挂件
.\doom-meter-setup.exe uninstall  # 移除三个客户端的配置与脚本
```

- 图形界面里三张卡片独立勾选，卡片上直接显示该客户端是否已检测到、MCP 与 Hook 是否已装；项目路径默认自动定位，也可手动填或点「自动检测路径」。
- 不传 `--agent` 时会列出菜单让你选：`1) Trae CN`、`2) Trae（国际版）`、`3) DeepSeek Harness`、`4) 三个全装`；命令行也接受 `trae-cn`、`trae`（别名 `intl`/`init`）、`dsh`（别名 `deepseek`/`harness`）、`both`（两个 Trae）、`all`（三个）。
- 配置位置随客户端不同：
  - Trae CN：MCP `%APPDATA%\Trae CN\User\mcp.json`，Hook `%USERPROFILE%\.trae-cn\hooks.json`，脚本 `%USERPROFILE%\.trae-cn\doom-meter\mood-hook.mjs`
  - Trae（国际版）：MCP `%APPDATA%\Trae\User\mcp.json`，Hook `%USERPROFILE%\.trae\hooks.json`，脚本 `%USERPROFILE%\.trae\doom-meter\mood-hook.mjs`
  - DeepSeek Harness（dsh）：MCP 写在 `%USERPROFILE%\.dsh\cordis.patch.yml` 的受管块里；上下文注入插件 `doom-meter-dsh` 的包由安装器铺到 `%USERPROFILE%\.dsh\doom-meter\plugin\`；模型侧工具名是 `mcp__doom-meter__*`
- dsh 的桌面 profile 只允许应用自己装插件（`npx @deepseek-ai/dsh plugin --profile desktop ...` 会被拒绝：`profile "desktop" is managed exclusively by the Electron application`），所以插件要在 dsh 里装一次：
  1. 打开 DeepSeek Harness → 设置 → 插件（插件管理）
  2. 选择「从本地目录安装 / 安装 bundle」，目录填 `%USERPROFILE%\.dsh\doom-meter\plugin`
  3. 或者直接对新会话说「用 plugin_manager 安装 C:\Users\<你>\.dsh\doom-meter\plugin」
  装好后 `status` 显示「注入插件：已安装」；升级只需重跑安装器刷新插件包，插件指向同一目录会自动生效。
- 插件监听 `agent/pre-step` 瀑布，每轮第一步注入当前怒气，队列里有用户操作时逐条注入「时间戳 + 怒气」并按文件清空，不启外部进程、不依赖 Claude Code 桥接。`%APPDATA%\用户彻底怒了\plugin\loaded.json` 是插件的加载标记（含进程号与时间）。
- 默认写全局 Hook（`SessionStart` / `UserPromptSubmit` / `PostToolUse` 三个事件），对所有工作区生效；界面选「只当前项目」或命令行加 `--scope project` 只写当前项目。
- 写入前自动备份 `.bak-<时间戳>`，其他 MCP 服务不受影响。
- 国际版需要先启动过一次，否则 `%APPDATA%\Trae\User` 不存在，工具会提示先启动。
- 装完重启对应客户端，并在「设置 > Hooks」确认开关已启用、运行方式选「本地自动运行」（沙箱可能读不到 `%APPDATA%`）。
- 项目目录变化后重新执行 `install`（脚本里的路径会自动更新）。

工具源码在 `tools\doom-meter-setup`（Rust，CLI 与 GUI 共用一个库），改完这样重新打包：

```powershell
cd tools\doom-meter-setup
cargo build --release
copy target\release\doom-meter-setup.exe ..\
copy target\release\doom-meter-setup-gui.exe ..\
```

可执行文件不入库（`.gitignore` 已排除 `*.exe`），发布时作为 Release 附件上传：

```powershell
gh release create v0.1.0 `
  app-rust\target\release\doom-meter.exe `
  tools\doom-meter-setup.exe `
  tools\doom-meter-setup-gui.exe `
  --title "v0.1.0" --notes "预编译挂件与安装器"
```

## 数据目录

`%APPDATA%\用户彻底怒了\`

- `config.json`：窗口位置、冷却档位、快捷键、可见性
- `state.json`：怒气值、版本号、时间戳、最近 100 条变化（时间倒序）
- `pending\`：用户操作待推送队列（一次操作一个 JSON，含时间戳与怒气值），Hook 注入模型上下文后自动删除
- `heartbeat.json`：每秒刷新，退出时 `running=false`
- `logs\main.log`：1MB 轮转，只记录事件与错误码

调试或测试时可用环境变量 `DOOM_METER_DATA_DIR` 指定其他目录（MCP 边车同样识别）。

## 测试

```powershell
cd app-rust
cargo test              # 134 通过 / 1 忽略（含 3 个 bin 级协议测试）
cargo clippy --all-targets   # 无警告
```

## 目录结构

```text
app-rust/               # 原生 Rust 版
├── src/
│   ├── model.rs        # 档位/冷却/趋势/滑条映射/时间
│   ├── state.rs        # 状态中枢、历史、步进合并、待推送事件
│   ├── config.rs       # config/state/heartbeat 读写与校验
│   ├── pending.rs      # 用户操作待推送队列
│   ├── face.rs         # Doomguy 32×32 像素脸（表情、抖动、呼吸、减少动态效果开关）
│   ├── paint.rs        # 软件渲染：屏幕容器、背景缓存、分段血条、动效图层、GDI 文字
│   ├── window.rs       # 分层窗口、输入、动效状态机与定时器、DPI、单实例
│   ├── tray.rs         # 托盘图标（含隐藏态红色脉冲）与菜单
│   ├── hotkey.rs       # 全局快捷键解析与注册
│   ├── settings.rs     # 原生快捷键设置面板（HUD 材质）
│   └── mcp/            # stdio 边车：三工具、等待中枢、资源订阅
└── tests/              # （单元测试与源码同文件）

tools/                  # 安装器（Rust，CLI + GUI）与 dsh 注入插件
scripts/mood-hook.mjs   # Trae Hook 脚本，由安装器内嵌后写到各客户端
```

## 设计文档

需求、功能、方案、系统、交互、UI、代码、任务与测试设计均在 `docs/` 下，编码按 `docs/task-plans/` 四阶段推进。

- `docs/design/ui-design-*.md` 与 `docs/design/interaction-design-*.md` 已按当前 Rust 实现更新；交互设计的 FB-001～FB-018 反馈在 [interaction-design](docs/design/interaction-design-20261202-doom-meter.md) §6.4 有逐条实现对照。
- 其余设计文档与 `docs/task-plans/` 是 Electron 阶段的历史记录，其中 `src/main`、`src/renderer`、`npm run build` 等路径与命令已随 Electron 版移除而失效，仅作设计沿革参考。

## 性能实测（本机 i7-13790F / 24 逻辑线程，2026-12-04 复测）

方法：`DOOM_METER_BOOT_TRACE` 取内部打点；`Get-Process` 采样 60s 的 `TotalProcessorTime` 增量；窗口静止、无鼠标悬停、默认冷却档位。

- 内部打点首帧绘制：50–90ms（多次启动实测；PowerShell `Start-Process` 往返会额外增加约 3s，不计入）
- 私有内存 2.4MB / 工作集 13.4MB
- 空闲 CPU：0.29%（按单核 100% 计）；除以 24 个逻辑处理器为 0.012%
- 每帧渲染约 0.86ms（绘制 0.25ms + 帧哈希 0.09ms + `UpdateLayeredWindow` 0.51ms），呼吸驱动约 2.8 帧/秒
- 134 条单元/协议测试通过；clippy 无警告

## 已知限制

- 高 DPI 下按 DPI 缩放窗口与画面，命中区使用逻辑坐标；设置面板按父窗口 DPI 等比缩放。
- 托盘菜单的实际手动点击建议在目标机器上再确认一次；菜单项与命令路由已由消息级测试覆盖。
- 系统开启「减少动态效果」时，会关闭脸部抖动、跨档脉冲、爆发光晕、受击闪红与扫描线；淡入淡出、表情切换与滑条补间保留。
- 首次启动引导文案（FB-015）与落盘失败的托盘气泡（FB-011）尚未实现，详见交互设计 §6.4。
