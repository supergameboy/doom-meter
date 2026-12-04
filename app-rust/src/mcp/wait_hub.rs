//! 等待中枢：等待用户手动改变怒气（自动冷却不唤醒）；超时返回当前快照并标注。
//!
//! 对应 TS 版 `src/mcp/wait-hub.ts`。TS 用 setInterval + Promise 实现并发等待；
//! Rust 版按任务要求改成阻塞轮询（默认 50ms 一次），语义保持一致：
//! 只有 `lastUserChangeVersion` 推进（用户操作）才可能满足条件，自动冷却推进的
//! `version` 不唤醒；超时则读一次最新状态并返回 `timed_out: true`。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::sleep;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::model::{now_ms, tier_of};

use super::error::{AppError, ErrorCode};
use super::state_reader::{StateReader, SERVICE_DOWN_MESSAGE};
use super::wire;

/// 轮询间隔（毫秒）
pub const DEFAULT_POLL_MS: u64 = 50;

/// 等待参数：全部由 tools 层校验并钳制后传入
#[derive(Clone, Copy, Debug)]
pub struct WaitOptions {
    pub after_version: u64,
    pub after_anger: i32,
    pub timeout_ms: u64,
    pub min_delta: i32,
    pub tier_only: bool,
}

/// 等待中枢：单次 wait 调用是阻塞的，期间主循环不处理其它请求
pub struct WaitHub {
    reader: Arc<StateReader>,
    poll_ms: u64,
    cancel: Option<Arc<AtomicBool>>,
}

impl WaitHub {
    pub fn new(reader: Arc<StateReader>) -> Self {
        Self {
            reader,
            poll_ms: DEFAULT_POLL_MS,
            cancel: None,
        }
    }

    /// 绑定断开标志：客户端关闭 stdin 后等待立即以 MCP_DISCONNECTED 结束
    pub fn with_cancel(mut self, cancel: Arc<AtomicBool>) -> Self {
        self.cancel = Some(cancel);
        self
    }

    /// 阻塞等待到条件满足 / 超时 / 断开
    pub fn wait(&self, options: &WaitOptions) -> Result<Value, AppError> {
        if !self.reader.is_online() {
            return Err(AppError::new(
                ErrorCode::MoodServiceUnavailable,
                SERVICE_DOWN_MESSAGE,
            ));
        }

        let deadline = Instant::now() + Duration::from_millis(options.timeout_ms);
        loop {
            if self.is_cancelled() {
                return Err(AppError::new(ErrorCode::McpDisconnected, "客户端已断开"));
            }
            if !self.reader.is_online() {
                return Err(AppError::new(
                    ErrorCode::MoodServiceUnavailable,
                    SERVICE_DOWN_MESSAGE,
                ));
            }
            let state = self.reader.read_state()?;
            let snapshot = wire::snapshot_from_state(&state, now_ms());

            // 只响应用户手动修改；自动冷却推进的版本不算变化
            if state.last_user_change_version > options.after_version
                && matches(options, state.anger)
            {
                return Ok(wire::wait_result_value(&snapshot, false));
            }

            let now = Instant::now();
            if now >= deadline {
                return Ok(wire::wait_result_value(&snapshot, true));
            }
            let remaining = deadline.saturating_duration_since(now);
            sleep(remaining.min(Duration::from_millis(self.poll_ms)));
        }
    }

    fn is_cancelled(&self) -> bool {
        self.cancel
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::SeqCst))
    }
}

fn matches(options: &WaitOptions, anger: i32) -> bool {
    if options.tier_only {
        return tier_of(anger) != tier_of(options.after_anger);
    }
    if options.min_delta > 0 {
        return (anger - options.after_anger).abs() >= options.min_delta;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::test_support::{state_json, write_state_after, TempDir};

    fn hub(dir: &TempDir) -> WaitHub {
        WaitHub::new(Arc::new(StateReader::new(dir.path())))
    }

    fn options(after_version: u64, after_anger: i32, timeout_ms: u64) -> WaitOptions {
        WaitOptions {
            after_version,
            after_anger,
            timeout_ms,
            min_delta: 0,
            tier_only: false,
        }
    }

    #[test]
    fn timeout_returns_latest_snapshot() {
        let dir = TempDir::new();
        dir.write_state(&state_json(50, 3, 3));
        dir.write_heartbeat(true, 0);
        let started = Instant::now();
        let value = hub(&dir)
            .wait(&options(3, 50, 300))
            .expect("超时应正常返回快照");
        assert_eq!(value["timed_out"], true);
        assert_eq!(value["anger"], 50);
        assert_eq!(value["version"], 3);
        assert!(started.elapsed() >= Duration::from_millis(280));
    }

    #[test]
    fn wakes_on_user_change() {
        let dir = TempDir::new();
        dir.write_state(&state_json(50, 3, 3));
        dir.write_heartbeat(true, 0);
        write_state_after(dir.path(), 150, &state_json(64, 4, 4));
        let value = hub(&dir)
            .wait(&options(3, 50, 5_000))
            .expect("用户操作应唤醒");
        assert_eq!(value["timed_out"], false);
        assert_eq!(value["anger"], 64);
        assert_eq!(value["version"], 4);
    }

    #[test]
    fn ignores_decay_only_version_bump() {
        let dir = TempDir::new();
        dir.write_state(&state_json(50, 3, 3));
        dir.write_heartbeat(true, 0);
        // 自动冷却：version 推进但 lastUserChangeVersion 不变
        write_state_after(dir.path(), 100, &state_json(48, 4, 3));
        let value = hub(&dir).wait(&options(3, 50, 600)).expect("应超时");
        assert_eq!(value["timed_out"], true);
        assert_eq!(value["anger"], 48);
    }

    #[test]
    fn ignores_change_at_or_below_after_version() {
        let dir = TempDir::new();
        dir.write_state(&state_json(50, 5, 5));
        dir.write_heartbeat(true, 0);
        // 用户操作把版本推到 6，但调用方要求 after_version=9
        write_state_after(dir.path(), 100, &state_json(80, 6, 6));
        let value = hub(&dir).wait(&options(9, 50, 600)).expect("应超时");
        assert_eq!(value["timed_out"], true);
    }

    #[test]
    fn tier_only_waits_for_tier_change() {
        let dir = TempDir::new();
        dir.write_state(&state_json(30, 1, 1));
        dir.write_heartbeat(true, 0);
        // 同档位内先变一次（不应唤醒），再跨档
        write_state_after(dir.path(), 100, &state_json(35, 2, 2));
        write_state_after(dir.path(), 400, &state_json(50, 3, 3));
        let mut opts = options(1, 30, 5_000);
        opts.tier_only = true;
        let value = hub(&dir).wait(&opts).expect("跨档应唤醒");
        assert_eq!(value["timed_out"], false);
        assert_eq!(value["tier"], "ANGRY");
        assert_eq!(value["anger"], 50);
    }

    #[test]
    fn min_delta_filters_small_changes() {
        let dir = TempDir::new();
        dir.write_state(&state_json(50, 1, 1));
        dir.write_heartbeat(true, 0);
        write_state_after(dir.path(), 100, &state_json(54, 2, 2));
        let mut opts = options(1, 50, 600);
        opts.min_delta = 10;
        let value = hub(&dir).wait(&opts).expect("应超时");
        assert_eq!(value["timed_out"], true);
        assert_eq!(value["anger"], 54);
    }

    #[test]
    fn min_delta_unblocks_on_large_change() {
        let dir = TempDir::new();
        dir.write_state(&state_json(50, 1, 1));
        dir.write_heartbeat(true, 0);
        write_state_after(dir.path(), 120, &state_json(62, 2, 2));
        let mut opts = options(1, 50, 5_000);
        opts.min_delta = 10;
        let value = hub(&dir).wait(&opts).expect("应唤醒");
        assert_eq!(value["timed_out"], false);
        assert_eq!(value["anger"], 62);
    }

    #[test]
    fn offline_service_reports_unavailable() {
        let dir = TempDir::new();
        dir.write_state(&state_json(50, 1, 1));
        dir.write_heartbeat(true, 60_000);
        let error = hub(&dir)
            .wait(&options(1, 50, 500))
            .expect_err("离线应报错");
        assert_eq!(error.code, ErrorCode::MoodServiceUnavailable);
        assert_eq!(error.message, SERVICE_DOWN_MESSAGE);
    }

    #[test]
    fn cancel_flag_aborts_wait() {
        let dir = TempDir::new();
        dir.write_state(&state_json(50, 1, 1));
        dir.write_heartbeat(true, 0);
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&cancel);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(120));
            flag.store(true, Ordering::SeqCst);
        });
        let hub = WaitHub::new(Arc::new(StateReader::new(dir.path()))).with_cancel(cancel);
        let error = hub
            .wait(&options(1, 50, 5_000))
            .expect_err("断开应终止等待");
        assert_eq!(error.code, ErrorCode::McpDisconnected);
        assert_eq!(error.message, "客户端已断开");
    }

    #[test]
    fn snapshot_of_wait_result_is_wire_shaped() {
        let dir = TempDir::new();
        dir.write_state(&state_json(0, 0, 0));
        dir.write_heartbeat(true, 0);
        let value = hub(&dir).wait(&options(0, 0, 100)).expect("超时应返回");
        let keys: Vec<&str> = value
            .as_object()
            .expect("应为对象")
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            vec![
                "anger",
                "tier",
                "tier_label",
                "version",
                "updated_at",
                "last_user_action_at",
                "idle_seconds",
                "trend",
                "timed_out"
            ]
        );
        assert_eq!(value["trend"], "steady");
        assert_eq!(value["tier_label"], "冷静");
    }
}
