//! 线格式：状态文件 → 快照 → MCP 输出（snake_case）。
//!
//! 对应 TS 版 `src/mcp/wire.ts`。tier / tierLabel / idleSeconds / trend
//! 都由边车推导，状态文件里不存在这几个字段。

use crate::model::{
    compute_trend, tier_of, MoodEvent, MoodEventWire, MoodSnapshot, MoodSnapshotWire, MoodState,
};

use super::error::AppError;

/// 从状态文件组装快照：tier / tierLabel / idleSeconds / trend 由边车推导
pub fn snapshot_from_state(state: &MoodState, now_ms: i64) -> MoodSnapshot {
    let idle_seconds = match crate::model::parse_iso_ms(&state.last_user_action_at) {
        // TS: Math.max(0, Math.floor((nowMs - lastAction) / 1000))
        Some(at) => ((now_ms - at) / 1000).max(0) as u64,
        None => 0,
    };
    MoodSnapshot {
        anger: state.anger,
        tier: tier_of(state.anger),
        version: state.version,
        updated_at: state.updated_at.clone(),
        last_user_action_at: state.last_user_action_at.clone(),
        idle_seconds,
        trend: compute_trend(&state.history, state.anger, now_ms),
    }
}

/// 快照 → 线格式 JSON 对象（键序与 TS 的 toWire 一致）
pub fn to_wire_value(snapshot: &MoodSnapshot) -> serde_json::Value {
    match serde_json::to_value(MoodSnapshotWire::from(snapshot)) {
        Ok(value) => value,
        Err(_) => serde_json::Value::Null,
    }
}

/// 历史事件 → 线格式 JSON 对象
pub fn event_to_wire_value(event: &MoodEvent) -> serde_json::Value {
    match serde_json::to_value(MoodEventWire::from(event)) {
        Ok(value) => value,
        Err(_) => serde_json::Value::Null,
    }
}

/// 等待结果：快照 + timed_out（键序与 TS 的展开写法一致）
pub fn wait_result_value(snapshot: &MoodSnapshot, timed_out: bool) -> serde_json::Value {
    let mut value = to_wire_value(snapshot);
    if let serde_json::Value::Object(map) = &mut value {
        map.insert("timed_out".to_string(), serde_json::Value::Bool(timed_out));
    }
    value
}

/// 工具失败时的文本内容：`{ "error": { "code", "message" } }`，两空格缩进
pub fn error_payload_text(code: &str, message: &str) -> String {
    let payload = serde_json::json!({ "error": { "code": code, "message": message } });
    pretty(&payload)
}

/// 与 `JSON.stringify(value, null, 2)` 一致的两空格缩进
pub fn pretty(value: &serde_json::Value) -> String {
    serde_json::to_string_pretty(value).unwrap_or_default()
}

/// 工具内部失败：把 AppError 写进统一错误载荷
pub fn error_text(error: &AppError) -> String {
    error_payload_text(error.code.as_str(), &error.message)
}

/// 向下取整并钳到 0（对应 `Math.max(0, Math.floor(value))`）
pub fn floor_to_u64(value: f64) -> u64 {
    if !value.is_finite() || value <= 0.0 {
        0
    } else {
        value.floor() as u64
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{now_ms, ChangeSource};

    #[test]
    fn snapshot_derives_tier_and_idle_seconds() {
        let now = now_ms();
        let state = MoodState {
            anger: 42,
            version: 7,
            updated_at: crate::model::now_iso(),
            last_user_action_at: crate::model::now_iso(),
            history: Vec::new(),
            last_change_source: ChangeSource::Slider,
            last_user_change_version: 7,
        };
        let snapshot = snapshot_from_state(&state, now);
        assert_eq!(snapshot.tier.label(), "火大");
        assert_eq!(snapshot.trend, crate::model::Trend::Steady);

        let wire = to_wire_value(&snapshot);
        assert_eq!(wire["anger"], 42);
        assert_eq!(wire["tier"], "ANGRY");
        assert_eq!(wire["tier_label"], "火大");
        assert_eq!(wire["version"], 7);
        assert_eq!(wire["trend"], "steady");
        assert!(wire.get("idle_seconds").is_some());
    }

    #[test]
    fn idle_seconds_never_negative() {
        let now = now_ms();
        let state = MoodState {
            anger: 0,
            version: 0,
            updated_at: crate::model::now_iso(),
            // 未来时间戳也按 0 处理
            last_user_action_at: crate::model::now_iso(),
            history: Vec::new(),
            last_change_source: ChangeSource::Restore,
            last_user_change_version: 0,
        };
        let snapshot = snapshot_from_state(&state, now - 5_000);
        assert_eq!(snapshot.idle_seconds, 0);
    }

    #[test]
    fn wait_result_appends_timed_out() {
        let snapshot = MoodSnapshot {
            anger: 12,
            tier: crate::model::Tier::Calm,
            version: 3,
            updated_at: crate::model::now_iso(),
            last_user_action_at: crate::model::now_iso(),
            idle_seconds: 2,
            trend: crate::model::Trend::Steady,
        };
        let value = wait_result_value(&snapshot, true);
        let text = serde_json::to_string(&value).unwrap();
        assert!(text.ends_with("\"timed_out\":true}"), "实际: {text}");
    }

    #[test]
    fn error_payload_is_two_space_indented() {
        let text = error_payload_text("INVALID_ARGUMENT", "参数 limit 必须是数字");
        assert_eq!(
            text,
            "{\n  \"error\": {\n    \"code\": \"INVALID_ARGUMENT\",\n    \"message\": \"参数 limit 必须是数字\"\n  }\n}"
        );
    }

    #[test]
    fn floor_to_u64_matches_js() {
        assert_eq!(floor_to_u64(-1.5), 0);
        assert_eq!(floor_to_u64(0.9), 0);
        assert_eq!(floor_to_u64(7.99), 7);
        assert_eq!(floor_to_u64(f64::NAN), 0);
    }
}
