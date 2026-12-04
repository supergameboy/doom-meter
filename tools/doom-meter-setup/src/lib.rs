//! doom-meter-setup 核心逻辑：写客户端 MCP 配置、安装 UserPromptSubmit Hook、卸载与状态检查。
//! CLI（`src/main.rs`）与 GUI（`src/bin/gui.rs`）共用本模块；日志通过回调输出，由调用方决定打印还是上屏。

use serde_json::{json, Value};
use std::env;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use sysinfo::{ProcessesToUpdate, System};

pub const MCP_NAME: &str = "doom-meter";
pub const HOOK_MARKER: &str = "mood-hook.mjs";

/// 参与推送的 Hook 事件：用户改完怒气后，这三个时机都能把待推送内容带进模型上下文。
/// Stop / Notification 不参与（前者用于拦截结束，后者忽略 stdout）。
pub const HOOK_EVENTS: [&str; 3] = ["SessionStart", "UserPromptSubmit", "PostToolUse"];

const HOOK_SCRIPT: &str = include_str!("../../../scripts/mood-hook.mjs");

/// 日志级别：GUI 按级别上色，CLI 直接打印。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Level {
    Info,
    Ok,
    Warn,
    Error,
}

pub type Sink<'a> = &'a mut dyn FnMut(Level, String);

fn emit(log: &mut dyn FnMut(Level, String), level: Level, text: impl Into<String>) {
    log(level, text.into());
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Agent {
    TraeCn,
    TraeIntl,
    Dsh,
}

impl Agent {
    pub const ALL: [Agent; 3] = [Agent::TraeCn, Agent::TraeIntl, Agent::Dsh];
    pub const TRAE: [Agent; 2] = [Agent::TraeCn, Agent::TraeIntl];

    pub fn display(self) -> &'static str {
        match self {
            Agent::TraeCn => "Trae CN",
            Agent::TraeIntl => "Trae（国际版）",
            Agent::Dsh => "DeepSeek Harness",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Agent::TraeCn => "trae-cn",
            Agent::TraeIntl => "trae",
            Agent::Dsh => "dsh",
        }
    }

    fn product_dir(self) -> &'static str {
        match self {
            Agent::TraeCn => "Trae CN",
            Agent::TraeIntl => "Trae",
            Agent::Dsh => "DeepSeek Harness",
        }
    }

    fn home_dir_name(self) -> &'static str {
        match self {
            Agent::TraeCn => ".trae-cn",
            Agent::TraeIntl => ".trae",
            Agent::Dsh => ".dsh",
        }
    }

    /// Trae 用 `%APPDATA%\<产品>\User`；dsh 直接把自己的 home 当配置根。
    pub fn user_dir(self) -> Result<PathBuf, String> {
        if self == Agent::Dsh {
            return self.home();
        }
        let appdata = env::var("APPDATA").map_err(|_| "缺少 APPDATA 环境变量".to_string())?;
        Ok(PathBuf::from(appdata).join(self.product_dir()).join("User"))
    }

    pub fn home(self) -> Result<PathBuf, String> {
        let profile =
            env::var("USERPROFILE").map_err(|_| "缺少 USERPROFILE 环境变量".to_string())?;
        Ok(PathBuf::from(profile).join(self.home_dir_name()))
    }

    pub fn hook_dir(self) -> Result<PathBuf, String> {
        Ok(self.home()?.join("doom-meter"))
    }

    /// 客户端是否安装并至少启动过一次（判断配置目录是否存在）。
    pub fn detected(self) -> bool {
        self.user_dir().map(|dir| dir.is_dir()).unwrap_or(false)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scope {
    Global,
    Project,
}

impl Scope {
    pub fn parse(value: &str) -> Result<Scope, String> {
        match value {
            "global" => Ok(Scope::Global),
            "project" => Ok(Scope::Project),
            other => Err(format!("未知 scope: {other}（可选 global / project）")),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Options {
    pub project: Option<PathBuf>,
    pub scope: Scope,
    pub dry_run: bool,
    pub agents: Option<Vec<Agent>>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            project: None,
            scope: Scope::Global,
            dry_run: false,
            agents: None,
        }
    }
}

/// 单个客户端的当前配置状态，供 GUI 展示徽标。
#[derive(Clone, Copy, Default, Debug)]
pub struct AgentState {
    pub detected: bool,
    pub mcp: bool,
    pub hook: bool,
    pub script: bool,
}

impl AgentState {
    pub fn configured(&self) -> bool {
        self.mcp || self.hook || self.script
    }
}

pub fn inspect(agent: Agent) -> Result<AgentState, String> {
    match agent {
        Agent::Dsh => {
            let home = agent.home()?;
            if !home.is_dir() {
                return Ok(AgentState::default());
            }
            let profile = dsh_profile_dir(&home);
            let module_index = profile
                .join("node_modules")
                .join(DSH_PLUGIN_NAME)
                .join("index.js");
            Ok(AgentState {
                detected: true,
                mcp: block_present(&home.join("cordis.patch.yml"), DSH_MCP_BEGIN),
                hook: dsh_plugin_installed(&home),
                script: module_index.is_file(),
            })
        }
        _ => {
            let user_dir = agent.user_dir()?;
            if !user_dir.is_dir() {
                return Ok(AgentState::default());
            }
            Ok(AgentState {
                detected: true,
                mcp: read_json(&user_dir.join("mcp.json"))
                    .ok()
                    .and_then(|root| root.get("mcpServers")?.get(MCP_NAME).cloned())
                    .is_some(),
                hook: hook_configured(&agent.home()?.join("hooks.json")),
                script: agent.hook_dir()?.join(HOOK_MARKER).is_file(),
            })
        }
    }
}

pub fn install(options: &Options, log: Sink) -> Result<(), String> {
    let project = resolve_project(options.project.as_deref())?;
    let server_js = project.join("dist").join("mcp").join("server.js");
    let rust_exe = rust_exe_path(&project);
    // 优先使用 Rust 边车；没有 Rust 构建时回退 Node 边车。
    let mcp = if rust_exe.is_file() {
        McpLaunch {
            command: rust_exe.display().to_string().replace('\\', "/"),
            args: vec!["--mcp".to_string()],
        }
    } else if server_js.is_file() {
        McpLaunch {
            command: node_executable(),
            args: vec![server_js.display().to_string().replace('\\', "/")],
        }
    } else {
        return Err(format!(
            "找不到 MCP 边车：{} 或 {}。请先构建 app-rust（cargo build --release），或执行 npm run build。",
            rust_exe.display(),
            server_js.display()
        ));
    };

    let agents = options
        .agents
        .clone()
        .filter(|agents| !agents.is_empty())
        .ok_or_else(|| "没有选择目标客户端".to_string())?;

    // 先校验全部目标，避免只装好一半。
    for agent in &agents {
        let user_dir = agent.user_dir()?;
        if !user_dir.is_dir() {
            return Err(format!(
                "未检测到 {}（缺少 {}）。请先启动一次该客户端再安装。",
                agent.display(),
                user_dir.display()
            ));
        }
    }

    emit(log, Level::Info, format!("项目：{}", project.display()));

    for agent in &agents {
        if *agent == Agent::Dsh {
            install_dsh(&mcp, options.dry_run, log)?;
            continue;
        }

        let user_dir = agent.user_dir()?;
        let mcp_path = user_dir.join("mcp.json");
        merge_mcp(&mcp_path, &mcp, options.dry_run, log)?;
        emit(
            log,
            Level::Ok,
            format!("{} · MCP 配置：{}", agent.display(), mcp_path.display()),
        );

        let hook_script = agent.hook_dir()?.join(HOOK_MARKER);
        let hooks_json = match options.scope {
            Scope::Project => project.join(".trae").join("hooks.json"),
            Scope::Global => agent.home()?.join("hooks.json"),
        };
        merge_hook(&hooks_json, &hook_script, options.dry_run, log)?;
        emit(
            log,
            Level::Ok,
            format!("{} · Hook 配置：{}", agent.display(), hooks_json.display()),
        );

        if options.dry_run {
            emit(
                log,
                Level::Info,
                format!(
                    "{} · 将写入脚本：{}",
                    agent.display(),
                    hook_script.display()
                ),
            );
        } else {
            fs::create_dir_all(agent.hook_dir()?)
                .map_err(|error| format!("创建目录失败：{error}"))?;
            fs::write(&hook_script, HOOK_SCRIPT)
                .map_err(|error| format!("写入 hook 脚本失败：{error}"))?;
            emit(
                log,
                Level::Ok,
                format!("{} · Hook 脚本：{}", agent.display(), hook_script.display()),
            );
        }
    }

    emit(log, Level::Ok, "配置已写入。");
    if agents.iter().any(|agent| *agent != Agent::Dsh) {
        emit(
            log,
            Level::Info,
            "Trae：重启客户端，在 设置 > MCP 里重连 doom-meter。",
        );
        emit(
            log,
            Level::Warn,
            "在 设置 > Hooks 把运行方式设为「本地自动运行」，并确认开关已打开（沙箱可能读不到 %APPDATA%）。",
        );
    }
    if agents.contains(&Agent::Dsh) {
        emit(
            log,
            Level::Info,
            "dsh：重启 DeepSeek Harness 后，模型侧会看到 mcp__doom-meter__* 工具。",
        );
    }
    Ok(())
}

/// MCP 边车启动方式：Rust 单文件（`doom-meter.exe --mcp`）或 Node 脚本。
#[derive(Clone, Debug)]
struct McpLaunch {
    command: String,
    args: Vec<String>,
}

fn install_dsh(mcp: &McpLaunch, dry_run: bool, log: Sink) -> Result<(), String> {
    let home = Agent::Dsh.home()?;
    let cordis = home.join("cordis.patch.yml");
    upsert_block(
        &cordis,
        DSH_MCP_BEGIN,
        DSH_MCP_END,
        &dsh_mcp_block(mcp),
        dry_run,
        log,
    )?;
    emit(
        log,
        Level::Ok,
        format!("DeepSeek Harness · MCP 配置：{}", cordis.display()),
    );

    let profile = dsh_profile_dir(&home);
    if !profile.is_dir() {
        emit(
            log,
            Level::Warn,
            format!(
                "未找到 dsh 的 {} profile，跳过上下文注入插件；先启动一次 DeepSeek Harness 再重装。",
                DSH_PROFILE
            ),
        );
        return Ok(());
    }

    let plugin_dir = home.join("doom-meter").join("plugin");
    if dry_run {
        emit(
            log,
            Level::Info,
            format!("DeepSeek Harness · 将写入插件包：{}", plugin_dir.display()),
        );
        return Ok(());
    }

    // 桌面 profile 只允许 dsh 自己管理插件：这里只铺包 + 清掉早期手工挂法
    remove_block(
        &profile.join("cordis.patch.yml"),
        DSH_PLUGIN_BEGIN,
        DSH_PLUGIN_END,
        false,
        log,
    )?;
    let legacy_dir = profile.join("node_modules").join(DSH_PLUGIN_NAME);
    if legacy_dir.exists() && fs::read_link(&legacy_dir).is_err() {
        fs::remove_dir_all(&legacy_dir).map_err(|error| format!("清理旧插件目录失败：{error}"))?;
    }

    fs::create_dir_all(&plugin_dir).map_err(|error| format!("创建目录失败：{error}"))?;
    fs::write(plugin_dir.join("package.json"), DSH_PLUGIN_MANIFEST)
        .map_err(|error| format!("写入插件清单失败：{error}"))?;
    fs::write(plugin_dir.join("index.js"), DSH_PLUGIN_MAIN)
        .map_err(|error| format!("写入插件代码失败：{error}"))?;
    fs::write(plugin_dir.join("cordis.patch.yml"), DSH_PLUGIN_PATCH)
        .map_err(|error| format!("写入插件补丁失败：{error}"))?;

    emit(
        log,
        Level::Ok,
        format!("DeepSeek Harness · 插件包已就绪：{}", plugin_dir.display()),
    );
    emit(
        log,
        Level::Info,
        "桌面 profile 只接受 dsh 应用自己安装插件（外部 CLI 会被拒绝），请按下面步骤装一次：",
    );
    emit(
        log,
        Level::Info,
        "1. 打开 DeepSeek Harness → 设置 → 插件（插件管理）",
    );
    emit(
        log,
        Level::Info,
        "2. 选择「从本地目录安装 / 安装 bundle」，目录填上面的插件包路径",
    );
    emit(
        log,
        Level::Info,
        "3. 或者直接对新会话说：用 plugin_manager 安装 <上面的路径>",
    );
    emit(
        log,
        Level::Info,
        "装好后重启 dsh，本工具「检查状态」会显示「注入插件：已安装」；以后升级只重跑本安装器，插件指向同一目录会自动更新。",
    );
    Ok(())
}

pub fn uninstall(options: &Options, log: Sink) -> Result<(), String> {
    let agents = options
        .agents
        .clone()
        .filter(|agents| !agents.is_empty())
        .unwrap_or_else(|| Agent::ALL.to_vec());

    let mut removed = false;
    for agent in &agents {
        let user_dir = agent.user_dir()?;
        if !user_dir.is_dir() {
            emit(
                log,
                Level::Warn,
                format!("跳过 {}：未检测到客户端目录", agent.display()),
            );
            continue;
        }

        if *agent == Agent::Dsh {
            let home = agent.home()?;
            let cordis = home.join("cordis.patch.yml");
            if remove_block(&cordis, DSH_MCP_BEGIN, DSH_MCP_END, options.dry_run, log)? {
                emit(
                    log,
                    Level::Ok,
                    format!(
                        "{} · 已移除 MCP 配置：{}",
                        agent.display(),
                        cordis.display()
                    ),
                );
                removed = true;
            }

            let profile = dsh_profile_dir(&home);
            if profile.is_dir() {
                let legacy = remove_block(
                    &profile.join("cordis.patch.yml"),
                    DSH_PLUGIN_BEGIN,
                    DSH_PLUGIN_END,
                    options.dry_run,
                    log,
                )?;
                let was_installed = dsh_plugin_installed(&home);
                if was_installed {
                    emit(
                        log,
                        Level::Warn,
                        "dsh 插件只能在应用内卸载：设置 → 插件 → 卸载 doom-meter-dsh，卸载完再执行本命令删除插件包。",
                    );
                    // 仍在应用里挂着时不删包目录，避免留下悬空链接
                    return Ok(());
                }
                if legacy {
                    removed = true;
                }
            }

            let hook_dir = home.join("doom-meter");
            if hook_dir.exists() {
                if options.dry_run {
                    emit(
                        log,
                        Level::Info,
                        format!("{} · 将删除目录：{}", agent.display(), hook_dir.display()),
                    );
                } else {
                    fs::remove_dir_all(&hook_dir)
                        .map_err(|error| format!("删除 {} 失败：{error}", hook_dir.display()))?;
                    emit(
                        log,
                        Level::Ok,
                        format!("{} · 已删除目录：{}", agent.display(), hook_dir.display()),
                    );
                }
                removed = true;
            }
            continue;
        }

        let mcp_path = user_dir.join("mcp.json");
        if remove_mcp(&mcp_path, options.dry_run, log)? {
            emit(
                log,
                Level::Ok,
                format!(
                    "{} · 已移除 MCP 条目：{}",
                    agent.display(),
                    mcp_path.display()
                ),
            );
            removed = true;
        }

        let hooks_json = agent.home()?.join("hooks.json");
        if remove_hook(&hooks_json, options.dry_run, log)? {
            emit(
                log,
                Level::Ok,
                format!(
                    "{} · 已移除全局 Hook：{}",
                    agent.display(),
                    hooks_json.display()
                ),
            );
            removed = true;
        }

        let hook_dir = agent.hook_dir()?;
        if hook_dir.exists() {
            if options.dry_run {
                emit(
                    log,
                    Level::Info,
                    format!("{} · 将删除目录：{}", agent.display(), hook_dir.display()),
                );
            } else {
                fs::remove_dir_all(&hook_dir)
                    .map_err(|error| format!("删除 {} 失败：{error}", hook_dir.display()))?;
                emit(
                    log,
                    Level::Ok,
                    format!("{} · 已删除目录：{}", agent.display(), hook_dir.display()),
                );
            }
            removed = true;
        }
    }

    let project = resolve_project_quiet(options.project.as_deref());
    if let Some(project) = project {
        let path = project.join(".trae").join("hooks.json");
        if path.is_file() && remove_hook(&path, options.dry_run, log)? {
            emit(
                log,
                Level::Ok,
                format!("项目 · 已移除 Hook：{}", path.display()),
            );
            removed = true;
        }
    }

    if !removed {
        emit(log, Level::Info, "没有需要移除的配置。");
    }
    emit(log, Level::Ok, "卸载完成，重启客户端后生效。");
    Ok(())
}

pub fn status(project: Option<&Path>, log: Sink) -> Result<(), String> {
    for agent in Agent::ALL {
        emit(log, Level::Info, format!("[{}]", agent.display()));
        let user_dir = agent.user_dir()?;
        if !user_dir.is_dir() {
            emit(
                log,
                Level::Warn,
                format!("  客户端：未检测到（{}）", user_dir.display()),
            );
            continue;
        }
        let state = inspect(agent)?;
        emit(
            log,
            Level::Info,
            format!("  客户端：已检测到（{}）", user_dir.display()),
        );

        if agent == Agent::Dsh {
            emit(
                log,
                if state.mcp { Level::Ok } else { Level::Warn },
                format!("  MCP：{}", yes_no(state.mcp)),
            );
            let plugin_dir = agent.hook_dir()?.join("plugin");
            let packaged = plugin_dir.join("index.js").is_file();
            emit(
                log,
                if state.hook { Level::Ok } else { Level::Warn },
                format!(
                    "  注入插件：{}",
                    if state.hook {
                        "已安装".to_string()
                    } else if packaged {
                        "未安装（插件包已就绪，需在 dsh 设置 → 插件 里安装）".to_string()
                    } else {
                        "未安装".to_string()
                    }
                ),
            );
            if packaged {
                emit(
                    log,
                    Level::Info,
                    format!("  插件包：{}", plugin_dir.display()),
                );
            }
            continue;
        }

        let events = configured_events(&agent.home()?.join("hooks.json"));
        emit(
            log,
            if state.mcp { Level::Ok } else { Level::Warn },
            format!("  MCP：{}", yes_no(state.mcp)),
        );
        emit(
            log,
            if events.len() == HOOK_EVENTS.len() {
                Level::Ok
            } else {
                Level::Warn
            },
            format!("  全局 Hook：{}", describe_events(&events)),
        );
        emit(
            log,
            if state.script { Level::Ok } else { Level::Warn },
            format!("  Hook 脚本：{}", yes_no(state.script)),
        );
    }

    emit(log, Level::Info, "[项目]");
    match resolve_project_quiet(project) {
        Some(project) => {
            let path = project.join(".trae").join("hooks.json");
            let events = configured_events(&path);
            emit(
                log,
                if events.len() == HOOK_EVENTS.len() {
                    Level::Ok
                } else {
                    Level::Warn
                },
                format!(
                    "  项目 Hook：{}（{}）",
                    describe_events(&events),
                    path.display()
                ),
            );
        }
        None => emit(
            log,
            Level::Warn,
            "  项目 Hook：没有找到项目根目录（需含 app-rust 构建或 dist/mcp/server.js）",
        ),
    }
    Ok(())
}

fn yes_no(value: bool) -> &'static str {
    if value {
        "已配置"
    } else {
        "未配置"
    }
}

fn hook_configured(path: &Path) -> bool {
    !configured_events(path).is_empty()
}

/// 该 hooks.json 里已经挂上 mood-hook 的事件列表
fn configured_events(path: &Path) -> Vec<&'static str> {
    let Ok(root) = read_json(path) else {
        return Vec::new();
    };
    HOOK_EVENTS
        .iter()
        .copied()
        .filter(|event| {
            root.get("hooks")
                .and_then(Value::as_object)
                .and_then(|hooks| hooks.get(*event))
                .and_then(Value::as_array)
                .map(|groups| {
                    groups
                        .iter()
                        .any(|group| group.to_string().contains(HOOK_MARKER))
                })
                .unwrap_or(false)
        })
        .collect()
}

fn describe_events(configured: &[&'static str]) -> String {
    if configured.is_empty() {
        return "未配置".to_string();
    }
    if configured.len() == HOOK_EVENTS.len() {
        return format!("已配置（{}）", configured.join(" / "));
    }
    let missing: Vec<&str> = HOOK_EVENTS
        .iter()
        .copied()
        .filter(|event| !configured.contains(event))
        .collect();
    format!(
        "部分配置（{}），缺少 {}",
        configured.join(" / "),
        missing.join(" / ")
    )
}

fn resolve_project(project: Option<&Path>) -> Result<PathBuf, String> {
    match project {
        Some(path) => Ok(path.to_path_buf()),
        None => detect_project_root(),
    }
}

fn resolve_project_quiet(project: Option<&Path>) -> Option<PathBuf> {
    match project {
        Some(path) => Some(path.to_path_buf()),
        None => detect_project_root().ok(),
    }
}

const DSH_MCP_BEGIN: &str = "# >>> doom-meter mcp (managed by doom-meter-setup) >>>";
const DSH_MCP_END: &str = "# <<< doom-meter mcp <<<";
/// 旧版手工块，仅用于清理迁移
const DSH_PLUGIN_BEGIN: &str = "# >>> doom-meter context (managed by doom-meter-setup) >>>";
const DSH_PLUGIN_END: &str = "# <<< doom-meter context <<<";
const DSH_PLUGIN_NAME: &str = "doom-meter-dsh";
const DSH_PROFILE: &str = "desktop";
const DSH_PLUGIN_MAIN: &str = include_str!("../../../tools/dsh-plugin/index.js");
const DSH_PLUGIN_MANIFEST: &str = include_str!("../../../tools/dsh-plugin/package.json");
const DSH_PLUGIN_PATCH: &str = include_str!("../../../tools/dsh-plugin/cordis.patch.yml");

fn node_executable() -> String {
    if let Ok(path) = env::var("PATH") {
        for dir in path.split(';') {
            if dir.trim().is_empty() {
                continue;
            }
            let candidate = Path::new(dir).join("node.exe");
            if candidate.is_file() {
                return candidate.display().to_string();
            }
        }
    }
    "node".to_string()
}

fn yaml_quote(value: &str) -> String {
    value.replace('\'', "''")
}

fn dsh_mcp_block(mcp: &McpLaunch) -> String {
    let template = r#"# >>> doom-meter mcp (managed by doom-meter-setup) >>>
- insert:
    - id: mcp-doom-meter
      name: '@deepseek-ai/dsh-mcp-client'
      config:
        serverName: doom-meter
        transport: stdio
        command: '__COMMAND__'
        args:
__ARGS__
# <<< doom-meter mcp <<<
"#;
    let args = mcp
        .args
        .iter()
        .map(|arg| format!("          - '{}'", yaml_quote(arg)))
        .collect::<Vec<_>>()
        .join("\n");
    template
        .replace("__COMMAND__", &yaml_quote(&mcp.command))
        .replace("__ARGS__", &args)
}

/// dsh 的 profile 目录（桌面客户端用 desktop）
fn dsh_profile_dir(home: &Path) -> PathBuf {
    home.join("profiles").join(DSH_PROFILE)
}

fn dsh_plugin_installed(home: &Path) -> bool {
    let profile = dsh_profile_dir(home);
    let Ok(manifest) = read_json(&profile.join("package.json")) else {
        return false;
    };
    let has_dep = manifest
        .get("dependencies")
        .and_then(|deps| deps.get(DSH_PLUGIN_NAME))
        .is_some();
    let in_bundles = manifest
        .pointer("/dsh/profile/bundles")
        .and_then(Value::as_array)
        .map(|bundles| {
            bundles
                .iter()
                .any(|item| item.as_str() == Some(DSH_PLUGIN_NAME))
        })
        .unwrap_or(false);
    let module = profile
        .join("node_modules")
        .join(DSH_PLUGIN_NAME)
        .join("index.js")
        .is_file();
    has_dep && in_bundles && module
}

fn block_present(path: &Path, begin: &str) -> bool {
    fs::read_to_string(path)
        .map(|text| text.contains(begin))
        .unwrap_or(false)
}

fn strip_block(text: &str, begin: &str, end: &str) -> (String, bool) {
    let mut output = String::with_capacity(text.len());
    let mut skipping = false;
    let mut removed = false;
    for line in text.split_inclusive('\n') {
        if skipping {
            if line.contains(end) {
                skipping = false;
            }
            removed = true;
            continue;
        }
        if line.contains(begin) {
            skipping = true;
            removed = true;
            continue;
        }
        output.push_str(line);
    }
    (output, removed)
}

fn upsert_block(
    path: &Path,
    begin: &str,
    end: &str,
    block: &str,
    dry_run: bool,
    log: Sink,
) -> Result<(), String> {
    let original = fs::read_to_string(path).unwrap_or_default();
    let (rest, _) = strip_block(&original, begin, end);
    let mut merged = rest.trim_end().to_string();
    if !merged.is_empty() {
        merged.push_str("\n\n");
    }
    merged.push_str(block.trim_end());
    merged.push('\n');
    if merged == original {
        return Ok(());
    }
    if dry_run {
        emit(log, Level::Info, format!("将更新：{}", path.display()));
        return Ok(());
    }
    backup(path, log)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| format!("创建目录失败：{error}"))?;
    }
    fs::write(path, merged).map_err(|error| format!("写入失败：{error}"))?;
    Ok(())
}

fn remove_block(
    path: &Path,
    begin: &str,
    end: &str,
    dry_run: bool,
    log: Sink,
) -> Result<bool, String> {
    let Ok(original) = fs::read_to_string(path) else {
        return Ok(false);
    };
    let (rest, removed) = strip_block(&original, begin, end);
    if !removed {
        return Ok(false);
    }
    if dry_run {
        emit(log, Level::Info, format!("将清理：{}", path.display()));
        return Ok(true);
    }
    backup(path, log)?;
    let merged = rest.trim_end();
    if merged.is_empty() {
        fs::remove_file(path).map_err(|error| format!("删除 {} 失败：{error}", path.display()))?;
    } else {
        fs::write(path, format!("{merged}\n")).map_err(|error| format!("写入失败：{error}"))?;
    }
    Ok(true)
}

fn merge_mcp(path: &Path, mcp: &McpLaunch, dry_run: bool, log: Sink) -> Result<(), String> {
    let mut root = read_json_or(path, json!({ "mcpServers": {} }));
    if !root.is_object() {
        root = json!({ "mcpServers": {} });
    }
    if !root
        .get("mcpServers")
        .map(Value::is_object)
        .unwrap_or(false)
    {
        root["mcpServers"] = json!({});
    }
    let servers = root["mcpServers"].as_object_mut().unwrap();
    servers.insert(
        MCP_NAME.to_string(),
        json!({
            "command": mcp.command,
            "args": mcp.args
        }),
    );

    if dry_run {
        emit(
            log,
            Level::Info,
            format!("将写入 MCP 条目：{}", path.display()),
        );
        return Ok(());
    }
    backup(path, log)?;
    write_json(path, &root)
}

fn remove_mcp(path: &Path, dry_run: bool, log: Sink) -> Result<bool, String> {
    let Ok(mut root) = read_json(path) else {
        return Ok(false);
    };
    let removed = root
        .get_mut("mcpServers")
        .and_then(Value::as_object_mut)
        .and_then(|servers| servers.remove(MCP_NAME))
        .is_some();
    if !removed {
        return Ok(false);
    }
    if dry_run {
        emit(
            log,
            Level::Info,
            format!("将移除 MCP 条目：{}", path.display()),
        );
        return Ok(true);
    }
    backup(path, log)?;
    write_json(path, &root)?;
    Ok(true)
}

fn merge_hook(path: &Path, hook_script: &Path, dry_run: bool, log: Sink) -> Result<(), String> {
    let mut root = read_json_or(path, json!({ "version": 1, "hooks": {} }));
    if !root.is_object() {
        root = json!({ "version": 1, "hooks": {} });
    }
    if root.get("version").is_none() {
        root["version"] = json!(1);
    }
    if !root.get("hooks").map(Value::is_object).unwrap_or(false) {
        root["hooks"] = json!({});
    }

    let script_path = hook_script.display().to_string().replace('\\', "/");
    let command = format!("node \"{script_path}\"");
    let hooks = root["hooks"].as_object_mut().unwrap();

    for event in HOOK_EVENTS {
        let entry = hooks.entry(event.to_string()).or_insert_with(|| json!([]));
        if !entry.is_array() {
            *entry = json!([]);
        }
        let groups = entry.as_array_mut().unwrap();
        // 只替换指向同一脚本的旧条目，保留另一个客户端的 Hook。
        groups.retain(|group| !group.to_string().contains(&script_path));
        groups.push(json!({
            "hooks": [{ "type": "command", "command": command, "timeout": 10 }]
        }));
    }

    if dry_run {
        emit(log, Level::Info, format!("将写入 Hook：{}", path.display()));
        return Ok(());
    }
    backup(path, log)?;
    write_json(path, &root)
}

fn remove_hook(path: &Path, dry_run: bool, log: Sink) -> Result<bool, String> {
    let Ok(mut root) = read_json(path) else {
        return Ok(false);
    };
    let mut removed = 0usize;
    let mut empty_events: Vec<String> = Vec::new();
    if let Some(hooks) = root.get_mut("hooks").and_then(Value::as_object_mut) {
        for (event, groups_value) in hooks.iter_mut() {
            let Some(groups) = groups_value.as_array_mut() else {
                continue;
            };
            let before = groups.len();
            groups.retain(|group| !group.to_string().contains(HOOK_MARKER));
            removed += before - groups.len();
            if groups.is_empty() {
                empty_events.push(event.clone());
            }
        }
        for event in empty_events {
            hooks.remove(&event);
        }
    }
    if removed == 0 {
        return Ok(false);
    }
    if dry_run {
        emit(log, Level::Info, format!("将移除 Hook：{}", path.display()));
        return Ok(true);
    }
    backup(path, log)?;
    write_json(path, &root)?;
    Ok(true)
}

fn read_json(path: &Path) -> Result<Value, ()> {
    let raw = fs::read_to_string(path).map_err(|_| ())?;
    serde_json::from_str(&raw).map_err(|_| ())
}

fn read_json_or(path: &Path, fallback: Value) -> Value {
    read_json(path).unwrap_or(fallback)
}

fn write_json(path: &Path, value: &Value) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| format!("创建目录失败：{error}"))?;
    }
    let text = serde_json::to_string_pretty(value).map_err(|error| error.to_string())?;
    let mut file = fs::File::create(path).map_err(|error| format!("写入失败：{error}"))?;
    file.write_all(text.as_bytes())
        .map_err(|error| format!("写入失败：{error}"))?;
    file.write_all(b"\n")
        .map_err(|error| format!("写入失败：{error}"))?;
    Ok(())
}

fn backup(path: &Path, log: Sink) -> Result<(), String> {
    if !path.is_file() {
        return Ok(());
    }
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| "config".to_string());
    let backup_path = path.with_file_name(format!("{file_name}.bak-{stamp}"));
    fs::copy(path, &backup_path).map_err(|error| format!("备份失败：{error}"))?;
    emit(
        log,
        Level::Info,
        format!("已备份：{}", backup_path.display()),
    );
    Ok(())
}

// ---------------- 挂件启动 / 停止 / 数据清理 ----------------

#[derive(Clone, Copy, Default, Debug)]
pub struct WidgetStatus {
    pub running: bool,
    pub anger: Option<u32>,
    pub tier: &'static str,
}

/// 挂件数据目录：优先 `DOOM_METER_DATA_DIR`，否则 `%APPDATA%\用户彻底怒了`。
pub fn data_dir() -> Result<PathBuf, String> {
    if let Ok(dir) = env::var("DOOM_METER_DATA_DIR") {
        if !dir.trim().is_empty() {
            return Ok(PathBuf::from(dir));
        }
    }
    let appdata = env::var("APPDATA").map_err(|_| "缺少 APPDATA 环境变量".to_string())?;
    Ok(PathBuf::from(appdata).join("用户彻底怒了"))
}

/// 心跳文件 5 秒内刷新且 `running: true` 视为挂件在跑；順带读出当前怒气。
pub fn widget_status() -> WidgetStatus {
    let Ok(dir) = data_dir() else {
        return WidgetStatus::default();
    };
    let heartbeat = dir.join("heartbeat.json");
    let fresh = fs::metadata(&heartbeat)
        .and_then(|meta| meta.modified())
        .map(|at| {
            SystemTime::now()
                .duration_since(at)
                .map(|age| age.as_secs() <= 5)
                .unwrap_or(false)
        })
        .unwrap_or(false);
    if !fresh {
        return WidgetStatus::default();
    }
    let running = read_json(&heartbeat)
        .ok()
        .and_then(|root| root.get("running")?.as_bool())
        .unwrap_or(false);
    if !running {
        return WidgetStatus::default();
    }

    let anger = read_json(&dir.join("state.json"))
        .ok()
        .and_then(|root| root.get("anger")?.as_f64())
        .map(|value| value.round().clamp(0.0, 100.0) as u32);
    WidgetStatus {
        running: true,
        anger,
        tier: anger.map(tier_label).unwrap_or(""),
    }
}

fn tier_label(anger: u32) -> &'static str {
    match anger {
        80.. => "核爆",
        60..=79 => "暴怒",
        40..=59 => "火大",
        20..=39 => "烦躁",
        _ => "冷静",
    }
}

fn electron_path(project: &Path) -> PathBuf {
    project
        .join("node_modules")
        .join("electron")
        .join("dist")
        .join("electron.exe")
}

/// Rust 原生挂件。存在时优先使用，启动快、内存低。
fn rust_exe_path(project: &Path) -> PathBuf {
    project
        .join("app-rust")
        .join("target")
        .join("release")
        .join("doom-meter.exe")
}

/// 直接运行挂件：优先 Rust 原生版，缺失时回退 Electron 版。
pub fn launch(options: &Options, log: Sink) -> Result<(), String> {
    let project = resolve_project(options.project.as_deref())?;
    let rust_exe = rust_exe_path(&project);
    let use_rust = rust_exe.is_file();

    if !use_rust {
        let entry = project.join("dist").join("main").join("index.js");
        if !entry.is_file() {
            return Err(format!(
                "找不到 {}。请先在项目里执行 npm run build，或构建 app-rust（cargo build --release）。",
                entry.display()
            ));
        }
        let electron = electron_path(&project);
        if !electron.is_file() {
            return Err(format!(
                "找不到 {}。请先在项目里执行 npm install。",
                electron.display()
            ));
        }
    }

    if widget_status().running {
        emit(log, Level::Info, "挂件已在运行，这次启动会聚焦到已有窗口。");
    }

    let mut command = if use_rust {
        Command::new(&rust_exe)
    } else {
        let electron = electron_path(&project);
        let mut command = Command::new(&electron);
        command.arg(&project);
        command
    };
    let child = command
        .current_dir(&project)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("启动失败：{error}"))?;

    emit(
        log,
        Level::Ok,
        format!(
            "已启动{}挂件（PID {}）。",
            if use_rust {
                " Rust 原生版"
            } else {
                " Electron 版"
            },
            child.id()
        ),
    );
    emit(log, Level::Info, "挂件在屏幕右下角；退出请用托盘右键菜单。");
    Ok(())
}

/// 结束本项目启动的挂件进程（CLI/GUI 共用入口）。
pub fn stop(options: &Options, log: Sink) -> Result<(), String> {
    let project = resolve_project(options.project.as_deref())?;
    kill_widget(&project, log).map(|_| ())
}

fn same_exe(left: &Path, right: &Path) -> bool {
    left.to_string_lossy()
        .eq_ignore_ascii_case(&right.to_string_lossy())
}

/// 结束本项目的挂件进程（Rust 原生版与 Electron 版都处理）。
pub fn kill_widget(project: &Path, log: Sink) -> Result<usize, String> {
    let candidates = [electron_path(project), rust_exe_path(project)];
    let mut killed = 0usize;
    {
        let mut system = System::new();
        system.refresh_processes(ProcessesToUpdate::All, true);
        for (pid, process) in system.processes() {
            let exe = process.exe();
            let matched = exe
                .map(|path| candidates.iter().any(|candidate| same_exe(path, candidate)))
                .unwrap_or(false);
            if matched && process.kill() {
                killed += 1;
                emit(
                    log,
                    Level::Info,
                    format!("已结束挂件进程 PID {}", pid.as_u32()),
                );
            }
        }
    }

    if killed == 0 {
        emit(log, Level::Info, "挂件没有在运行。");
        return Ok(0);
    }

    for _ in 0..20 {
        if widget_pids(&candidates).is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    emit(log, Level::Ok, format!("挂件已停止（{killed} 个进程）。"));
    Ok(killed)
}

fn widget_pids(candidates: &[PathBuf]) -> Vec<sysinfo::Pid> {
    let mut system = System::new();
    system.refresh_processes(ProcessesToUpdate::All, true);
    system
        .processes()
        .iter()
        .filter(|(_, process)| {
            process
                .exe()
                .map(|path| candidates.iter().any(|candidate| same_exe(path, candidate)))
                .unwrap_or(false)
        })
        .map(|(pid, _)| *pid)
        .collect()
}

/// 删除挂件数据目录（配置、怒气历史、日志）。
pub fn purge_data(log: Sink) -> Result<(), String> {
    let dir = data_dir()?;
    if !dir.exists() {
        emit(
            log,
            Level::Info,
            format!("数据目录不存在：{}", dir.display()),
        );
        return Ok(());
    }
    if !dir.is_absolute() || dir.components().count() < 4 {
        return Err(format!("拒绝删除可疑路径：{}", dir.display()));
    }
    fs::remove_dir_all(&dir).map_err(|error| format!("删除 {} 失败：{error}", dir.display()))?;
    emit(log, Level::Ok, format!("已删除数据目录：{}", dir.display()));
    Ok(())
}

/// 卸载全部：停挂件 → 清数据 → 移除两个客户端的 MCP / Hook / 脚本。
pub fn uninstall_all(options: &Options, log: Sink) -> Result<(), String> {
    match resolve_project_quiet(options.project.as_deref()) {
        Some(project) => {
            kill_widget(&project, log)?;
        }
        None => emit(
            log,
            Level::Warn,
            "没有定位到项目目录，跳过停止挂件（其余步骤继续）。",
        ),
    }

    purge_data(log)?;

    let mut targets = options.clone();
    targets.agents = Some(Agent::ALL.to_vec());
    uninstall(&targets, log)?;
    Ok(())
}

pub fn detect_project_root() -> Result<PathBuf, String> {
    if let Ok(home) = env::var("DOOM_METER_HOME") {
        let path = PathBuf::from(home);
        if is_project_root(&path) {
            return Ok(path);
        }
    }

    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.to_path_buf());
        }
    }
    if let Ok(cwd) = env::current_dir() {
        candidates.push(cwd);
    }

    for start in candidates {
        let mut current = Some(start.as_path());
        for _ in 0..6 {
            let Some(dir) = current else { break };
            if is_project_root(dir) {
                return Ok(dir.to_path_buf());
            }
            current = dir.parent();
        }
    }

    Err("找不到项目根目录，请手动指定（需包含 app-rust/target/release/doom-meter.exe 或 dist/mcp/server.js）".to_string())
}

/// 项目根标志：Rust 构建产物或 Node MCP 边车，二者有其一即可。
fn is_project_root(dir: &Path) -> bool {
    dir.join("package.json").is_file()
        && (rust_exe_path(dir).is_file()
            || dir.join("dist").join("mcp").join("server.js").is_file())
}
