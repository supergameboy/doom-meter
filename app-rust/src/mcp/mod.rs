//! MCP stdio 边车：Electron 版 `src/mcp/*.ts` 的 Rust 移植。
//!
//! 对外只暴露 [`run`]：阻塞读 stdin、写 stdout；stdout 只输出 JSON-RPC 行，
//! 日志一律走 stderr。文件分工与 TS 版一一对应：
//!
//! | Rust | TypeScript |
//! |------|------------|
//! | `server.rs` | `server.ts` + SDK 的 stdio 传输层 |
//! | `wire.rs` | `wire.ts` |
//! | `tools.rs` | `tools.ts` |
//! | `wait_hub.rs` | `wait-hub.ts` |
//! | `state_reader.rs` | `state-reader.ts` |
//! | `mood_resource.rs` | `mood-resource.ts` |
//! | `instructions.rs` | `instructions.ts` |
//! | `error.rs` | `shared/errors.ts` |

pub mod error;
pub mod instructions;
pub mod mood_resource;
pub mod server;
pub mod state_reader;
pub mod tools;
pub mod wait_hub;
pub mod wire;

#[cfg(test)]
mod test_support;

use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::mpsc::channel;
use std::sync::Mutex;
use std::time::Duration;

use crate::model::DATA_DIR_NAME;
use server::Session;

/// stdout 全局互斥：响应与后台推送都经此写出，保证一行不被另一行打断
static STDOUT_LOCK: Mutex<()> = Mutex::new(());

/// 数据目录：`DOOM_METER_DATA_DIR` 覆盖 → `%APPDATA%\用户彻底怒了` →
/// `(USERPROFILE|HOME)\用户彻底怒了`
pub fn data_dir() -> PathBuf {
    if let Ok(override_dir) = std::env::var("DOOM_METER_DATA_DIR") {
        if !override_dir.trim().is_empty() {
            return PathBuf::from(override_dir);
        }
    }
    if let Ok(app_data) = std::env::var("APPDATA") {
        if !app_data.is_empty() {
            return PathBuf::from(app_data).join(DATA_DIR_NAME);
        }
    }
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .unwrap_or_else(|_| ".".to_string());
    PathBuf::from(home).join(DATA_DIR_NAME)
}

/// 写一行 JSON-RPC 到 stdout；客户端已断开时静默忽略写失败
pub fn write_message(message: &serde_json::Value) {
    let line = match serde_json::to_string(message) {
        Ok(line) => line,
        Err(error) => {
            log_line(&format!("序列化失败: {error}"));
            return;
        }
    };
    let _guard = STDOUT_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut stdout = std::io::stdout().lock();
    let _ = stdout.write_all(line.as_bytes());
    let _ = stdout.write_all(b"\n");
    let _ = stdout.flush();
}

/// 日志只走 stderr，绝不污染协议流
pub(crate) fn log_line(message: &str) {
    eprintln!("[mcp] {message}");
}

/// 边车主循环：阻塞读 stdin、按行分派、把响应写回 stdout。
///
/// 由 `main.rs` 在 `--mcp` 参数下调用；本函数不返回。
pub fn run() -> ! {
    let session = Session::new(data_dir());

    // 资源推送线程：250ms 轮询一次，只在用户手动修改时推 notifications/resources/updated
    let resource = session.resource();
    let reader = session.reader();
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_millis(mood_resource::DEFAULT_POLL_MS));
        let push = match resource.lock() {
            Ok(mut guard) => guard.poll(&reader),
            Err(poisoned) => poisoned.into_inner().poll(&reader),
        };
        if let Some(notification) = push {
            write_message(&notification);
        }
    });

    // stdin 读取线程：主循环可能正阻塞在 wait 里，断开信号要靠它置位
    let cancel = session.cancel_flag();
    let (sender, receiver) = channel::<String>();
    std::thread::spawn(move || {
        let stdin = std::io::stdin();
        for line in stdin.lock().lines() {
            match line {
                Ok(line) => {
                    if sender.send(line).is_err() {
                        return;
                    }
                }
                Err(error) => {
                    log_line(&format!("stdin 读取失败: {error}"));
                    break;
                }
            }
        }
        // EOF：让正在等待的 wait 以 MCP_DISCONNECTED 结束
        cancel.store(true, Ordering::SeqCst);
    });

    while let Ok(line) = receiver.recv() {
        if let Some(response) = session.handle_line(&line) {
            write_message(&response);
        }
    }

    // 客户端已关闭 stdin：清空订阅后退出
    session.dispose();
    std::process::exit(0)
}
