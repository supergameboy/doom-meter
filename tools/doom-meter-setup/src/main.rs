use doom_meter_setup as setup;
use doom_meter_setup::{Agent, Level, Options, Scope};
use std::env;
use std::io::{self, Write};
use std::path::PathBuf;

struct Cli {
    command: String,
    options: Options,
    interactive: bool,
}

fn main() {
    let mut cli = match parse_args() {
        Ok(Some(cli)) => cli,
        Ok(None) => return,
        Err(message) => {
            eprintln!("参数错误：{message}");
            std::process::exit(2);
        }
    };

    if let Err(message) = run(&mut cli) {
        eprintln!("失败：{message}");
        if cli.interactive {
            pause();
        }
        std::process::exit(1);
    }

    if cli.interactive {
        pause();
    }
}

fn run(cli: &mut Cli) -> Result<(), String> {
    if cli.command == "install" && cli.options.agents.is_none() {
        cli.options.agents = Some(prompt_agent()?);
    }

    let mut log = |level: Level, text: String| {
        if level == Level::Error {
            eprintln!("{text}");
        } else {
            println!("{text}");
        }
    };

    match cli.command.as_str() {
        "install" => setup::install(&cli.options, &mut log),
        "uninstall" => setup::uninstall(&cli.options, &mut log),
        "status" => setup::status(cli.options.project.as_deref(), &mut log),
        "launch" => setup::launch(&cli.options, &mut log),
        "stop" => setup::stop(&cli.options, &mut log),
        _ => unreachable!(),
    }
}

fn parse_args() -> Result<Option<Cli>, String> {
    let args: Vec<String> = env::args().skip(1).collect();
    let interactive = args.is_empty();
    let mut cli = Cli {
        command: "install".to_string(),
        options: Options::default(),
        interactive,
    };

    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "install" | "uninstall" | "status" | "launch" | "stop" => {
                cli.command = args[index].clone()
            }
            "--project" => {
                index += 1;
                let value = args.get(index).ok_or("--project 需要一个目录参数")?;
                cli.options.project = Some(PathBuf::from(value));
            }
            "--scope" => {
                index += 1;
                let value = args.get(index).ok_or("--scope 需要 global 或 project")?;
                cli.options.scope = Scope::parse(value)?;
            }
            "--agent" => {
                index += 1;
                let value = args.get(index).ok_or("--agent 需要目标 agent")?;
                cli.options.agents = Some(parse_agent(value)?);
            }
            "--dry-run" => cli.options.dry_run = true,
            "-h" | "--help" => {
                print_help();
                return Ok(None);
            }
            other => return Err(format!("未知参数: {other}")),
        }
        index += 1;
    }
    Ok(Some(cli))
}

fn parse_agent(value: &str) -> Result<Vec<Agent>, String> {
    match value {
        "trae-cn" | "cn" => Ok(vec![Agent::TraeCn]),
        "trae" | "trae-intl" | "intl" | "init" => Ok(vec![Agent::TraeIntl]),
        "dsh" | "deepseek" | "harness" => Ok(vec![Agent::Dsh]),
        "both" => Ok(Agent::TRAE.to_vec()),
        "all" => Ok(Agent::ALL.to_vec()),
        other => Err(format!(
            "未知 agent: {other}（可选 trae-cn / trae / dsh / both / all）"
        )),
    }
}

fn print_help() {
    println!(
        "doom-meter-setup — 用户彻底怒了 Trae 配置工具

用法：
  doom-meter-setup install [--agent trae-cn|trae|dsh|both|all] [--scope global|project] [--project <目录>] [--dry-run]
  doom-meter-setup uninstall [--agent trae-cn|trae|dsh|both|all] [--dry-run]
  doom-meter-setup status [--project <目录>]
  doom-meter-setup launch [--project <目录>]   # 优先启动 Rust 原生版，缺失时回退 Electron
  doom-meter-setup stop [--project <目录>]      # 结束本项目启动的挂件进程

说明：
  install    写入所选 agent 的 MCP 配置，并安装 SessionStart / UserPromptSubmit / PostToolUse Hook
  uninstall  移除所选 agent 的 MCP 条目、Hook 条目和已安装脚本
  status     只读检查三个 agent 的配置（项目 Hook 可用 --project 指定）

  --agent      目标客户端：trae-cn（Trae CN）/ trae（国际版，别名 intl、init）
               dsh（DeepSeek Harness，别名 deepseek、harness）/ both（两个 Trae）/ all（三个）
               安装时不带该参数会交互询问
  --scope      global 写 %USERPROFILE%\\<.trae-cn|.trae>\\hooks.json（默认）
               project 写 <项目>\\.trae\\hooks.json
  --project    指定项目根目录；默认自动向上查找 Rust 构建或 dist/mcp/server.js
  --dry-run    只打印将要做的修改，不写文件

图形界面：doom-meter-setup-gui.exe（配置 + 启动挂件 + 卸载全部，适合不熟悉命令行时使用）"
    );
}

fn prompt_agent() -> Result<Vec<Agent>, String> {
    println!("请选择要安装到的 agent：");
    println!("  1) Trae CN");
    println!("  2) Trae（国际版）");
    println!("  3) DeepSeek Harness（dsh）");
    println!("  4) 三个全装");
    print!("输入序号（默认 1）：");
    let _ = io::stdout().flush();
    let mut line = String::new();
    io::stdin()
        .read_line(&mut line)
        .map_err(|error| format!("读取输入失败：{error}"))?;
    match line.trim() {
        "" | "1" => Ok(vec![Agent::TraeCn]),
        "2" => Ok(vec![Agent::TraeIntl]),
        "3" => Ok(vec![Agent::Dsh]),
        "4" => Ok(Agent::ALL.to_vec()),
        other => Err(format!("无效序号: {other}")),
    }
}

fn pause() {
    print!("\n按回车退出…");
    let _ = io::stdout().flush();
    let mut line = String::new();
    let _ = io::stdin().read_line(&mut line);
}
