//! `mood://current` 资源：读取、订阅集合、只在用户手动修改时推送
//! `notifications/resources/updated`。
//!
//! 对应 TS 版 `src/mcp/mood-resource.ts`。TS 里由 250ms 的 setInterval 轮询；
//! 这里把「轮询一次」抽成 `poll`，由 `run()` 的后台线程按同样的间隔调用，
//! 单元测试则可以同步地逐次触发。

use std::collections::HashSet;

use serde_json::{json, Value};

use crate::model::now_ms;

use super::error::{AppError, ErrorCode};
use super::state_reader::{StateReader, SERVICE_DOWN_MESSAGE};
use super::wire;

/// 资源 URI
pub const MOOD_RESOURCE_URI: &str = "mood://current";
/// 轮询间隔（毫秒）
pub const DEFAULT_POLL_MS: u64 = 250;

/// 资源状态：订阅集合 + 上一次见到的用户操作版本
pub struct MoodResource {
    subscriptions: HashSet<String>,
    /// None 表示还没建立基线（首次轮询只记录，不推送）
    last_user_change_version: Option<u64>,
}

impl Default for MoodResource {
    fn default() -> Self {
        Self::new()
    }
}

impl MoodResource {
    pub fn new() -> Self {
        Self {
            subscriptions: HashSet::new(),
            last_user_change_version: None,
        }
    }

    pub fn subscribe(&mut self, uri: &str) {
        self.subscriptions.insert(uri.to_string());
    }

    pub fn unsubscribe(&mut self, uri: &str) {
        self.subscriptions.remove(uri);
    }

    /// 清空订阅（服务关闭时调用）
    pub fn dispose(&mut self) {
        self.subscriptions.clear();
    }

    /// `resources/list` 的资源清单
    pub fn descriptors() -> Value {
        json!([{
            "uri": MOOD_RESOURCE_URI,
            "name": "当前怒气",
            "title": "当前怒气",
            "description": "用户当前怒气值、档位与趋势（JSON）；用户手动修改时更新",
            "mimeType": "application/json"
        }])
    }

    /// `resources/read`：挂件离线时报 MOOD_SERVICE_UNAVAILABLE
    pub fn read(&self, reader: &StateReader, uri: &str) -> Result<Value, AppError> {
        if !reader.is_online() {
            return Err(AppError::new(
                ErrorCode::MoodServiceUnavailable,
                SERVICE_DOWN_MESSAGE,
            ));
        }
        let state = reader.read_state()?;
        let snapshot = wire::snapshot_from_state(&state, now_ms());
        let text = wire::pretty(&wire::to_wire_value(&snapshot));
        Ok(json!({
            "contents": [{
                "uri": uri,
                "mimeType": "application/json",
                "text": text
            }]
        }))
    }

    /// 轮询一次：发现用户操作且已订阅时返回要推送的通知消息
    pub fn poll(&mut self, reader: &StateReader) -> Option<Value> {
        // 短暂读失败时保持静默，等下一次轮询
        if !reader.is_online() {
            return None;
        }
        let state = reader.read_state().ok()?;
        match self.last_user_change_version {
            None => {
                self.last_user_change_version = Some(state.last_user_change_version);
                return None;
            }
            Some(last) => {
                if state.last_user_change_version <= last {
                    return None;
                }
                self.last_user_change_version = Some(state.last_user_change_version);
            }
        }
        if !self.subscriptions.contains(MOOD_RESOURCE_URI) {
            return None;
        }
        Some(json!({
            "jsonrpc": "2.0",
            "method": "notifications/resources/updated",
            "params": { "uri": MOOD_RESOURCE_URI }
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::test_support::{state_json, TempDir};

    #[test]
    fn read_returns_pretty_snapshot_text() {
        let dir = TempDir::new();
        dir.write_state(&state_json(67, 8, 8));
        dir.write_heartbeat(true, 0);
        let reader = StateReader::new(dir.path());
        let value = MoodResource::new()
            .read(&reader, MOOD_RESOURCE_URI)
            .expect("应能读取资源");
        assert_eq!(value["contents"][0]["uri"], MOOD_RESOURCE_URI);
        assert_eq!(value["contents"][0]["mimeType"], "application/json");
        let text = value["contents"][0]["text"].as_str().expect("文本内容");
        assert!(text.contains("\n  \"anger\": 67"), "实际: {text}");
        let parsed: Value = serde_json::from_str(text).unwrap();
        assert_eq!(parsed["tier"], "FURIOUS");
        assert_eq!(parsed["tier_label"], "暴怒");
    }

    #[test]
    fn read_reports_unavailable_when_offline() {
        let dir = TempDir::new();
        dir.write_state(&state_json(67, 8, 8));
        dir.write_heartbeat(true, 30_000);
        let error = MoodResource::new()
            .read(&StateReader::new(dir.path()), MOOD_RESOURCE_URI)
            .expect_err("离线应报错");
        assert_eq!(error.code, ErrorCode::MoodServiceUnavailable);
        assert_eq!(error.message, SERVICE_DOWN_MESSAGE);
    }

    #[test]
    fn read_reports_unreadable_state() {
        let dir = TempDir::new();
        dir.write_heartbeat(true, 0);
        dir.write_raw("state.json", "坏的");
        let error = MoodResource::new()
            .read(&StateReader::new(dir.path()), MOOD_RESOURCE_URI)
            .expect_err("状态文件损坏应报错");
        assert_eq!(error.code, ErrorCode::StateFileUnreadable);
    }

    #[test]
    fn poll_baselines_then_pushes_only_user_changes() {
        let dir = TempDir::new();
        dir.write_state(&state_json(50, 3, 3));
        dir.write_heartbeat(true, 0);
        let reader = StateReader::new(dir.path());
        let mut resource = MoodResource::new();
        resource.subscribe(MOOD_RESOURCE_URI);

        // 首次轮询只建立基线
        assert!(resource.poll(&reader).is_none());

        // 自动冷却：version 前进但用户版本不变 → 不推送
        dir.write_state(&state_json(49, 4, 3));
        assert!(resource.poll(&reader).is_none());

        // 用户操作 → 推送
        dir.write_state(&state_json(70, 5, 4));
        let notification = resource.poll(&reader).expect("用户操作应推送");
        assert_eq!(notification["method"], "notifications/resources/updated");
        assert_eq!(notification["params"]["uri"], MOOD_RESOURCE_URI);
        assert_eq!(notification["jsonrpc"], "2.0");

        // 同一次用户操作不会重复推送
        assert!(resource.poll(&reader).is_none());
    }

    #[test]
    fn poll_skips_push_without_subscription() {
        let dir = TempDir::new();
        dir.write_state(&state_json(50, 3, 3));
        dir.write_heartbeat(true, 0);
        let reader = StateReader::new(dir.path());
        let mut resource = MoodResource::new();
        assert!(resource.poll(&reader).is_none());

        dir.write_state(&state_json(70, 5, 4));
        assert!(resource.poll(&reader).is_none(), "未订阅不应推送");

        resource.subscribe(MOOD_RESOURCE_URI);
        dir.write_state(&state_json(80, 6, 5));
        assert!(resource.poll(&reader).is_some());
    }

    #[test]
    fn unsubscribe_stops_push() {
        let dir = TempDir::new();
        dir.write_state(&state_json(50, 3, 3));
        dir.write_heartbeat(true, 0);
        let reader = StateReader::new(dir.path());
        let mut resource = MoodResource::new();
        resource.subscribe(MOOD_RESOURCE_URI);
        assert!(resource.poll(&reader).is_none());

        resource.unsubscribe(MOOD_RESOURCE_URI);
        dir.write_state(&state_json(70, 4, 4));
        assert!(resource.poll(&reader).is_none());
    }

    #[test]
    fn descriptors_expose_single_json_resource() {
        let value = MoodResource::descriptors();
        assert_eq!(value.as_array().unwrap().len(), 1);
        assert_eq!(value[0]["uri"], MOOD_RESOURCE_URI);
        assert_eq!(value[0]["name"], "当前怒气");
        assert_eq!(value[0]["mimeType"], "application/json");
    }
}
