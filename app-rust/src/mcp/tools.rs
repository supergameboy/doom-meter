//! 三个只读工具：get_mood / wait_for_mood_change / get_mood_history。
//!
//! 对应 TS 版 `src/mcp/tools.ts`：参数校验与钳制规则、错误码、输出键序全部一致。
//! 工具内部错误不以 JSON-RPC error 返回，而是作为「文本结果 + isError」返回，
//! 文本内容是 `{ "error": { "code", "message" } }`。

use serde_json::{json, Map, Value};

use crate::model::now_ms;

use super::error::{AppError, ErrorCode};
use super::state_reader::{StateReader, SERVICE_DOWN_MESSAGE};
use super::wait_hub::{WaitHub, WaitOptions};
use super::wire;

pub const TOOL_GET_MOOD: &str = "get_mood";
pub const TOOL_WAIT_FOR_MOOD_CHANGE: &str = "wait_for_mood_change";
pub const TOOL_GET_MOOD_HISTORY: &str = "get_mood_history";

/// 默认值 / 边界（与 TS 版一致）
const DEFAULT_TIMEOUT_SECONDS: f64 = 30.0;
const MIN_TIMEOUT_SECONDS: f64 = 1.0;
const MAX_TIMEOUT_SECONDS: f64 = 300.0;
const DEFAULT_MIN_DELTA: f64 = 0.0;
const MIN_MIN_DELTA: f64 = 0.0;
const MAX_MIN_DELTA: f64 = 100.0;
const DEFAULT_LIMIT: f64 = 20.0;
const MIN_LIMIT: f64 = 1.0;
const MAX_LIMIT: f64 = 100.0;

/// `tools/list` 的工具清单（含标题、描述、输入 schema）
pub fn descriptors() -> Value {
    json!([
        {
            "name": TOOL_GET_MOOD,
            "title": "读取当前怒气",
            "description": "【每轮先读】返回用户当前怒气（0–100）、档位、趋势与空闲秒数。每次收到用户新请求时先调用本工具，再决定回应的语气和长度；同一轮内不要重复调用。挂件未运行时返回 MOOD_SERVICE_UNAVAILABLE。",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": TOOL_WAIT_FOR_MOOD_CHANGE,
            "title": "等待怒气变化",
            "description": "等待用户手动改变怒气（自动冷却不会唤醒，也不会推送），变化后 200ms 内返回；超时返回当前快照并标注 timed_out=true。参数越界会被钳制。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "after_version": {},
                    "timeout_seconds": {},
                    "min_delta": {},
                    "tier_only": {}
                }
            }
        },
        {
            "name": TOOL_GET_MOOD_HISTORY,
            "title": "读取怒气历史",
            "description": "读取最近的怒气变化记录，最多 100 条，时间倒序。limit 默认 20。",
            "inputSchema": {
                "type": "object",
                "properties": { "limit": {} }
            }
        }
    ])
}

/// 调用工具：None 表示工具名不存在（由协议层转成 JSON-RPC error）
pub fn call_tool(
    name: &str,
    arguments: &Map<String, Value>,
    reader: &StateReader,
    wait_hub: &WaitHub,
) -> Option<Value> {
    match name {
        TOOL_GET_MOOD => Some(get_mood(reader)),
        TOOL_WAIT_FOR_MOOD_CHANGE => Some(wait_for_mood_change(arguments, reader, wait_hub)),
        TOOL_GET_MOOD_HISTORY => Some(get_mood_history(arguments, reader)),
        _ => None,
    }
}

fn ok(payload: Value) -> Value {
    json!({
        "content": [{ "type": "text", "text": wire::pretty(&payload) }]
    })
}

fn fail(error: &AppError) -> Value {
    json!({
        "content": [{ "type": "text", "text": wire::error_text(error) }],
        "isError": true
    })
}

/// 统一把 AppError 转成文本错误结果
fn run_tool(operation: impl FnOnce() -> Result<Value, AppError>) -> Value {
    match operation() {
        Ok(payload) => ok(payload),
        Err(error) => fail(&error),
    }
}

fn get_mood(reader: &StateReader) -> Value {
    run_tool(|| {
        if !reader.is_online() {
            return Err(AppError::new(
                ErrorCode::MoodServiceUnavailable,
                SERVICE_DOWN_MESSAGE,
            ));
        }
        let state = reader.read_state()?;
        Ok(wire::to_wire_value(&wire::snapshot_from_state(
            &state,
            now_ms(),
        )))
    })
}

fn wait_for_mood_change(
    arguments: &Map<String, Value>,
    reader: &StateReader,
    wait_hub: &WaitHub,
) -> Value {
    run_tool(|| {
        let after_version_raw = read_number(arguments, "after_version")?;
        let timeout_raw = read_number(arguments, "timeout_seconds")?;
        let min_delta_raw = read_number(arguments, "min_delta")?;
        let tier_only = read_boolean(arguments, "tier_only")?.unwrap_or(false);

        let timeout_seconds = normalize_timeout_seconds(timeout_raw);
        let min_delta = normalize_min_delta(min_delta_raw);

        if !reader.is_online() {
            return Err(AppError::new(
                ErrorCode::MoodServiceUnavailable,
                SERVICE_DOWN_MESSAGE,
            ));
        }
        let state = reader.read_state()?;
        let snapshot = wire::snapshot_from_state(&state, now_ms());
        let after_version = match after_version_raw {
            None => state.version,
            Some(raw) => wire::floor_to_u64(raw),
        };

        wait_hub.wait(&WaitOptions {
            after_version,
            after_anger: snapshot.anger,
            timeout_ms: ts_round(timeout_seconds * 1000.0) as u64,
            min_delta,
            tier_only,
        })
    })
}

fn get_mood_history(arguments: &Map<String, Value>, reader: &StateReader) -> Value {
    run_tool(|| {
        let limit_raw = read_number(arguments, "limit")?;
        let limit = normalize_limit(limit_raw) as usize;
        if !reader.is_online() {
            return Err(AppError::new(
                ErrorCode::MoodServiceUnavailable,
                SERVICE_DOWN_MESSAGE,
            ));
        }
        let state = reader.read_state()?;
        let events: Vec<Value> = state
            .history
            .iter()
            .take(limit)
            .map(wire::event_to_wire_value)
            .collect();
        Ok(json!({ "events": events, "total": state.history.len() }))
    })
}

/// 缺省 / null → None；非数字 → INVALID_ARGUMENT
fn read_number(arguments: &Map<String, Value>, name: &str) -> Result<Option<f64>, AppError> {
    match arguments.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(number)) => Ok(number.as_f64()),
        Some(_) => Err(AppError::invalid_argument(format!(
            "参数 {name} 必须是数字"
        ))),
    }
}

/// 缺省 / null → None；非布尔 → INVALID_ARGUMENT
fn read_boolean(arguments: &Map<String, Value>, name: &str) -> Result<Option<bool>, AppError> {
    match arguments.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(flag)) => Ok(Some(*flag)),
        Some(_) => Err(AppError::invalid_argument(format!(
            "参数 {name} 必须是布尔值"
        ))),
    }
}

/// timeout_seconds：缺省 30，钳制到 1–300
fn normalize_timeout_seconds(raw: Option<f64>) -> f64 {
    clamp_number(
        raw.unwrap_or(DEFAULT_TIMEOUT_SECONDS),
        MIN_TIMEOUT_SECONDS,
        MAX_TIMEOUT_SECONDS,
    )
}

/// min_delta：缺省 0，钳制到 0–100 后取整
fn normalize_min_delta(raw: Option<f64>) -> i32 {
    ts_round(clamp_number(
        raw.unwrap_or(DEFAULT_MIN_DELTA),
        MIN_MIN_DELTA,
        MAX_MIN_DELTA,
    )) as i32
}

/// limit：缺省 20，钳制到 1–100 后取整
fn normalize_limit(raw: Option<f64>) -> i32 {
    ts_round(clamp_number(
        raw.unwrap_or(DEFAULT_LIMIT),
        MIN_LIMIT,
        MAX_LIMIT,
    )) as i32
}

fn clamp_number(value: f64, min: f64, max: f64) -> f64 {
    if value.is_nan() {
        return min;
    }
    value.max(min).min(max)
}

/// 与 JS `Math.round` 一致：.5 向正无穷取整
fn ts_round(value: f64) -> f64 {
    (value + 0.5).floor()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::test_support::{event_json, state_json_with_history, TempDir};
    use std::sync::Arc;

    struct Fixture {
        _dir: TempDir,
        reader: Arc<StateReader>,
        wait_hub: WaitHub,
    }

    impl Fixture {
        fn new(state: &Value) -> Self {
            let dir = TempDir::new();
            dir.write_state(state);
            dir.write_heartbeat(true, 0);
            let reader = Arc::new(StateReader::new(dir.path()));
            let wait_hub = WaitHub::new(Arc::clone(&reader));
            Self {
                _dir: dir,
                reader,
                wait_hub,
            }
        }

        fn call(&self, name: &str, args: Value) -> Value {
            let map = match args {
                Value::Object(map) => map,
                _ => Map::new(),
            };
            call_tool(name, &map, &self.reader, &self.wait_hub).expect("工具应存在")
        }

        /// 取出工具结果里的 JSON 文本
        fn payload(&self, result: &Value) -> Value {
            let text = result["content"][0]["text"].as_str().expect("应有文本内容");
            serde_json::from_str(text).expect("文本应是 JSON")
        }
    }

    fn args(pairs: &[(&str, Value)]) -> Value {
        let mut map = Map::new();
        for (key, value) in pairs {
            map.insert((*key).to_string(), value.clone());
        }
        Value::Object(map)
    }

    #[test]
    fn get_mood_returns_wire_snapshot() {
        let fixture = Fixture::new(&state_json_with_history(
            42,
            7,
            7,
            vec![event_json(20, 30, now_ms() - 60_000)],
        ));
        let result = fixture.call(TOOL_GET_MOOD, Value::Null);
        assert!(result.get("isError").is_none());
        let payload = fixture.payload(&result);
        assert_eq!(payload["anger"], 42);
        assert_eq!(payload["tier"], "ANGRY");
        assert_eq!(payload["tier_label"], "火大");
        assert_eq!(payload["version"], 7);
        assert_eq!(payload["trend"], "rising");
        assert!(payload["updated_at"].as_str().unwrap().ends_with('Z'));
        assert!(payload["last_user_action_at"].as_str().is_some());
    }

    #[test]
    fn get_mood_offline_returns_error_code() {
        let dir = TempDir::new();
        dir.write_state(&state_json_with_history(42, 7, 7, vec![]));
        dir.write_heartbeat(true, 60_000);
        let reader = Arc::new(StateReader::new(dir.path()));
        let wait_hub = WaitHub::new(Arc::clone(&reader));
        let result = call_tool(TOOL_GET_MOOD, &Map::new(), &reader, &wait_hub).unwrap();
        assert_eq!(result["isError"], true);
        let text = result["content"][0]["text"].as_str().unwrap();
        let payload: Value = serde_json::from_str(text).unwrap();
        assert_eq!(payload["error"]["code"], "MOOD_SERVICE_UNAVAILABLE");
        assert_eq!(payload["error"]["message"], SERVICE_DOWN_MESSAGE);
    }

    #[test]
    fn get_mood_unreadable_state_returns_error_code() {
        let dir = TempDir::new();
        dir.write_heartbeat(true, 0);
        dir.write_raw("state.json", "{坏的");
        let reader = Arc::new(StateReader::new(dir.path()));
        let wait_hub = WaitHub::new(Arc::clone(&reader));
        let result = call_tool(TOOL_GET_MOOD, &Map::new(), &reader, &wait_hub).unwrap();
        assert_eq!(result["isError"], true);
        let payload: Value =
            serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(payload["error"]["code"], "STATE_FILE_UNREADABLE");
    }

    #[test]
    fn history_is_newest_first_and_counts_total() {
        let now = now_ms();
        let events = vec![
            event_json(20, 60, now - 10_000),
            event_json(10, 20, now - 120_000),
            event_json(0, 10, now - 240_000),
        ];
        let fixture = Fixture::new(&state_json_with_history(60, 3, 3, events));
        let result = fixture.call(TOOL_GET_MOOD_HISTORY, args(&[("limit", json!(2))]));
        let payload = fixture.payload(&result);
        assert_eq!(payload["total"], 3);
        let events = payload["events"].as_array().unwrap();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0]["to"], 60);
        assert_eq!(events[1]["to"], 20);
        assert_eq!(events[0]["source"], "slider");
        assert_eq!(events[0]["tier_changed"], true);
        assert!(
            events[0].get("tierChanged").is_none(),
            "线格式用 snake_case"
        );
    }

    #[test]
    fn history_default_limit_is_twenty() {
        let now = now_ms();
        let events: Vec<Value> = (0..25)
            .map(|index| event_json(0, index, now - index as i64 * 1_000))
            .collect();
        let fixture = Fixture::new(&state_json_with_history(24, 25, 25, events));
        let payload = fixture.payload(&fixture.call(TOOL_GET_MOOD_HISTORY, Value::Null));
        assert_eq!(payload["events"].as_array().unwrap().len(), 20);
        assert_eq!(payload["total"], 25);
    }

    #[test]
    fn history_limit_is_clamped_to_range() {
        let now = now_ms();
        let events: Vec<Value> = (0..5)
            .map(|index| event_json(0, index, now - index as i64 * 1_000))
            .collect();
        let fixture = Fixture::new(&state_json_with_history(4, 5, 5, events));

        let lower =
            fixture.payload(&fixture.call(TOOL_GET_MOOD_HISTORY, args(&[("limit", json!(0))])));
        assert_eq!(lower["events"].as_array().unwrap().len(), 1);
        assert_eq!(lower["total"], 5);

        let negative =
            fixture.payload(&fixture.call(TOOL_GET_MOOD_HISTORY, args(&[("limit", json!(-20))])));
        assert_eq!(negative["events"].as_array().unwrap().len(), 1);

        let upper =
            fixture.payload(&fixture.call(TOOL_GET_MOOD_HISTORY, args(&[("limit", json!(1000))])));
        assert_eq!(upper["events"].as_array().unwrap().len(), 5);

        // 2.6 → Math.round → 3
        let rounded =
            fixture.payload(&fixture.call(TOOL_GET_MOOD_HISTORY, args(&[("limit", json!(2.6))])));
        assert_eq!(rounded["events"].as_array().unwrap().len(), 3);
    }

    #[test]
    fn history_rejects_non_numeric_limit() {
        let fixture = Fixture::new(&state_json_with_history(10, 1, 1, vec![]));
        for raw in [json!("3"), json!(true), json!([1]), json!({ "a": 1 })] {
            let result = fixture.call(TOOL_GET_MOOD_HISTORY, args(&[("limit", raw)]));
            assert_eq!(result["isError"], true);
            let payload = fixture.payload(&result);
            assert_eq!(payload["error"]["code"], "INVALID_ARGUMENT");
            assert_eq!(payload["error"]["message"], "参数 limit 必须是数字");
        }
    }

    #[test]
    fn wait_rejects_wrong_argument_types() {
        let fixture = Fixture::new(&state_json_with_history(10, 1, 1, vec![]));
        let cases = [
            ("after_version", json!("1"), "参数 after_version 必须是数字"),
            (
                "timeout_seconds",
                json!(true),
                "参数 timeout_seconds 必须是数字",
            ),
            ("min_delta", json!("5"), "参数 min_delta 必须是数字"),
            ("tier_only", json!("yes"), "参数 tier_only 必须是布尔值"),
            ("tier_only", json!(1), "参数 tier_only 必须是布尔值"),
        ];
        for (name, raw, message) in cases {
            let result = fixture.call(TOOL_WAIT_FOR_MOOD_CHANGE, args(&[(name, raw)]));
            assert_eq!(result["isError"], true, "参数 {name} 应报错");
            let payload = fixture.payload(&result);
            assert_eq!(payload["error"]["code"], "INVALID_ARGUMENT");
            assert_eq!(payload["error"]["message"], message);
        }
    }

    #[test]
    fn wait_timeout_is_clamped_to_one_second_minimum() {
        let fixture = Fixture::new(&state_json_with_history(10, 1, 1, vec![]));
        let started = std::time::Instant::now();
        let payload = fixture.payload(&fixture.call(
            TOOL_WAIT_FOR_MOOD_CHANGE,
            args(&[("timeout_seconds", json!(0))]),
        ));
        assert_eq!(payload["timed_out"], true);
        assert!(started.elapsed() >= std::time::Duration::from_millis(950));
    }

    #[test]
    fn wait_negative_timeout_still_waits_one_second() {
        let fixture = Fixture::new(&state_json_with_history(10, 1, 1, vec![]));
        let started = std::time::Instant::now();
        let payload = fixture.payload(&fixture.call(
            TOOL_WAIT_FOR_MOOD_CHANGE,
            args(&[("timeout_seconds", json!(-5))]),
        ));
        assert_eq!(payload["timed_out"], true);
        assert!(started.elapsed() >= std::time::Duration::from_millis(950));
    }

    #[test]
    fn wait_after_version_defaults_to_current_version() {
        let fixture = Fixture::new(&state_json_with_history(10, 9, 9, vec![]));
        // 不传 after_version 时取 state.version=9，因此已有历史不会立即唤醒
        let payload = fixture.payload(&fixture.call(
            TOOL_WAIT_FOR_MOOD_CHANGE,
            args(&[("timeout_seconds", json!(1))]),
        ));
        assert_eq!(payload["timed_out"], true);
        assert_eq!(payload["version"], 9);
    }

    #[test]
    fn normalizers_match_typescript_clamping() {
        assert_eq!(normalize_timeout_seconds(None), 30.0);
        assert_eq!(normalize_timeout_seconds(Some(0.0)), 1.0);
        assert_eq!(normalize_timeout_seconds(Some(-8.0)), 1.0);
        assert_eq!(normalize_timeout_seconds(Some(999.0)), 300.0);
        assert_eq!(normalize_timeout_seconds(Some(12.5)), 12.5);

        assert_eq!(normalize_min_delta(None), 0);
        assert_eq!(normalize_min_delta(Some(-3.0)), 0);
        assert_eq!(normalize_min_delta(Some(999.0)), 100);
        assert_eq!(normalize_min_delta(Some(2.5)), 3);
        assert_eq!(normalize_min_delta(Some(2.4)), 2);

        assert_eq!(normalize_limit(None), 20);
        assert_eq!(normalize_limit(Some(0.4)), 1);
        assert_eq!(normalize_limit(Some(1000.0)), 100);
        assert_eq!(normalize_limit(Some(2.5)), 3);
    }

    #[test]
    fn unknown_tool_returns_none() {
        let fixture = Fixture::new(&state_json_with_history(10, 1, 1, vec![]));
        assert!(call_tool(
            "no_such_tool",
            &Map::new(),
            &fixture.reader,
            &fixture.wait_hub
        )
        .is_none());
    }

    #[test]
    fn descriptors_list_three_tools() {
        let value = descriptors();
        let names: Vec<&str> = value
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["name"].as_str().unwrap())
            .collect();
        assert_eq!(
            names,
            vec![
                TOOL_GET_MOOD,
                TOOL_WAIT_FOR_MOOD_CHANGE,
                TOOL_GET_MOOD_HISTORY
            ]
        );
        assert_eq!(value[0]["inputSchema"]["type"], "object");
        assert!(value[1]["inputSchema"]["properties"]["tier_only"].is_object());
    }
}
