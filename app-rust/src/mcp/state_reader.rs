//! 边车读取器：读 heartbeat.json 判活、读 state.json 取值、3×20ms 重试；不写任何文件。
//!
//! 对应 TS 版 `src/mcp/state-reader.ts`。解析策略同样是「缺字段给默认值，
//! 关键字段类型不对才报 STATE_FILE_UNREADABLE」，因此不能直接用 serde 反序列化
//! `model::MoodState`（它对字段是强约束的）。

use std::fs;
use std::path::PathBuf;
use std::thread::sleep;
use std::time::Duration;

use serde_json::Value;

use crate::model::{
    clamp_anger, now_iso, now_ms, parse_iso_ms, ChangeSource, Heartbeat, MoodEvent, MoodState,
    HEARTBEAT_STALE_MS,
};

use super::error::{AppError, ErrorCode};
use super::wire::floor_to_u64;

/// 挂件不可用时的统一文案（tools / wait-hub / resource 三处共用）
pub const SERVICE_DOWN_MESSAGE: &str = "挂件未运行或心跳过期，请先启动挂件";

/// 读失败重试次数与间隔（与常量表 READ_RETRY_COUNT / READ_RETRY_DELAY_MS 一致）
pub const READ_RETRY_COUNT: usize = 3;
pub const READ_RETRY_DELAY_MS: u64 = 20;

/// 边车读取器：只读 state.json 与 heartbeat.json
pub struct StateReader {
    dir: PathBuf,
    retry_count: usize,
    retry_delay_ms: u64,
    stale_ms: u64,
}

impl StateReader {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: dir.into(),
            retry_count: READ_RETRY_COUNT,
            retry_delay_ms: READ_RETRY_DELAY_MS,
            stale_ms: HEARTBEAT_STALE_MS,
        }
    }

    pub fn state_path(&self) -> PathBuf {
        self.dir.join("state.json")
    }

    pub fn heartbeat_path(&self) -> PathBuf {
        self.dir.join("heartbeat.json")
    }

    /// 心跳存在、running 为 true、且 5 秒内更新过
    pub fn is_online(&self) -> bool {
        let Some(heartbeat) = self.try_read_heartbeat() else {
            return false;
        };
        if !heartbeat.running {
            return false;
        }
        let Some(at) = parse_iso_ms(&heartbeat.heartbeat_at) else {
            return false;
        };
        now_ms() - at <= self.stale_ms as i64
    }

    pub fn read_state(&self) -> Result<MoodState, AppError> {
        self.with_retry(|| self.read_state_once())
    }

    pub fn read_heartbeat(&self) -> Result<Heartbeat, AppError> {
        self.with_retry(|| self.read_heartbeat_once())
    }

    fn read_state_once(&self) -> Result<MoodState, AppError> {
        let raw = fs::read_to_string(self.state_path()).map_err(|_| {
            AppError::new(
                ErrorCode::StateFileUnreadable,
                "状态文件读取失败，请稍后重试",
            )
        })?;
        parse_state(&raw)
    }

    fn read_heartbeat_once(&self) -> Result<Heartbeat, AppError> {
        let raw = fs::read_to_string(self.heartbeat_path()).map_err(|_| {
            AppError::new(
                ErrorCode::StateFileUnreadable,
                "状态文件读取失败，请稍后重试",
            )
        })?;
        parse_heartbeat(&raw)
    }

    /// 连续失败重试；最后一次的错误原样抛出
    fn with_retry<T>(&self, operation: impl Fn() -> Result<T, AppError>) -> Result<T, AppError> {
        let mut last_error: Option<AppError> = None;
        for attempt in 0..=self.retry_count {
            match operation() {
                Ok(value) => return Ok(value),
                Err(error) => {
                    last_error = Some(error);
                    if attempt < self.retry_count {
                        sleep(Duration::from_millis(self.retry_delay_ms));
                    }
                }
            }
        }
        Err(last_error.unwrap_or_else(|| {
            AppError::new(
                ErrorCode::StateFileUnreadable,
                "状态文件读取失败，请稍后重试",
            )
        }))
    }

    fn try_read_heartbeat(&self) -> Option<Heartbeat> {
        self.read_heartbeat().ok()
    }
}

fn parse_state(raw: &str) -> Result<MoodState, AppError> {
    let parsed: Value = serde_json::from_str(raw).map_err(|_| {
        AppError::new(
            ErrorCode::StateFileUnreadable,
            "状态文件解析失败，请稍后重试",
        )
    })?;
    let Some(source) = parsed.as_object() else {
        return Err(AppError::new(
            ErrorCode::StateFileUnreadable,
            "状态文件格式不正确",
        ));
    };

    let anger = source
        .get("anger")
        .and_then(Value::as_f64)
        .ok_or_else(|| AppError::new(ErrorCode::StateFileUnreadable, "状态文件缺少怒气值"))?;
    let version = source
        .get("version")
        .and_then(Value::as_f64)
        .ok_or_else(|| AppError::new(ErrorCode::StateFileUnreadable, "状态文件缺少版本号"))?;

    let now_iso_value = now_iso();
    let history = source
        .get("history")
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(parse_event).collect::<Vec<_>>())
        .unwrap_or_default();

    let last_user_change_version = match source.get("lastUserChangeVersion").and_then(Value::as_f64)
    {
        Some(value) if value >= 0.0 => floor_to_u64(value),
        _ => floor_to_u64(version),
    };

    Ok(MoodState {
        anger: clamp_anger(anger),
        version: floor_to_u64(version),
        updated_at: iso_or_now(source.get("updatedAt"), &now_iso_value),
        last_user_action_at: iso_or_now(source.get("lastUserActionAt"), &now_iso_value),
        history,
        last_change_source: source
            .get("lastChangeSource")
            .and_then(Value::as_str)
            .and_then(parse_source)
            .unwrap_or(ChangeSource::Restore),
        last_user_change_version,
    })
}

fn parse_event(raw: &Value) -> Option<MoodEvent> {
    let source = raw.as_object()?;
    let at = source.get("at").and_then(Value::as_str)?;
    parse_iso_ms(at)?;
    let from = source.get("from").and_then(Value::as_f64)?;
    let to = source.get("to").and_then(Value::as_f64)?;
    let source_name = source.get("source").and_then(Value::as_str)?;
    Some(MoodEvent {
        at: at.to_string(),
        from: clamp_anger(from),
        to: clamp_anger(to),
        source: parse_source(source_name)?,
        tier_changed: source.get("tierChanged").and_then(Value::as_bool) == Some(true),
    })
}

fn parse_heartbeat(raw: &str) -> Result<Heartbeat, AppError> {
    let parsed: Value = serde_json::from_str(raw)
        .map_err(|_| AppError::new(ErrorCode::StateFileUnreadable, "心跳文件解析失败"))?;
    let Some(source) = parsed.as_object() else {
        return Err(AppError::new(
            ErrorCode::StateFileUnreadable,
            "心跳文件格式不正确",
        ));
    };
    Ok(Heartbeat {
        schema_version: 1,
        heartbeat_at: source
            .get("heartbeatAt")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        running: source.get("running").and_then(Value::as_bool) == Some(true),
    })
}

fn parse_source(value: &str) -> Option<ChangeSource> {
    match value {
        "slider" => Some(ChangeSource::Slider),
        "wheel" => Some(ChangeSource::Wheel),
        "key" => Some(ChangeSource::Key),
        "click" => Some(ChangeSource::Click),
        "hotkey" => Some(ChangeSource::Hotkey),
        "zero" => Some(ChangeSource::Zero),
        "decay" => Some(ChangeSource::Decay),
        "restore" => Some(ChangeSource::Restore),
        _ => None,
    }
}

/// 字符串且能解析成时间就沿用，否则用当前时间
fn iso_or_now(raw: Option<&Value>, fallback: &str) -> String {
    match raw.and_then(Value::as_str) {
        Some(text) if parse_iso_ms(text).is_some() => text.to_string(),
        _ => fallback.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::test_support::{state_json, TempDir};
    use crate::model::ChangeSource;

    #[test]
    fn reads_state_and_tolerates_missing_optional_fields() {
        let dir = TempDir::new();
        dir.write_json(
            "state.json",
            &serde_json::json!({
                "anger": 37.6,
                "version": 4.9,
                "history": [{
                    "at": "2026-01-01T00:00:00.000Z",
                    "from": 10,
                    "to": 37,
                    "source": "slider",
                    "tierChanged": true
                }, { "at": "不是时间", "from": 1, "to": 2, "source": "key" }, 7],
                "lastChangeSource": "不认识的来源"
            }),
        );
        let reader = StateReader::new(dir.path());
        let state = reader.read_state().expect("应能读取状态");
        assert_eq!(state.anger, 38);
        assert_eq!(state.version, 4);
        assert_eq!(state.history.len(), 1);
        assert_eq!(state.history[0].source, ChangeSource::Slider);
        assert!(state.history[0].tier_changed);
        assert_eq!(state.last_change_source, ChangeSource::Restore);
        // 缺 lastUserChangeVersion 时退回 version
        assert_eq!(state.last_user_change_version, 4);
        assert!(parse_iso_ms(&state.updated_at).is_some());
    }

    #[test]
    fn missing_state_file_reports_unreadable() {
        let dir = TempDir::new();
        let reader = StateReader::new(dir.path());
        let error = reader.read_state().expect_err("缺文件应报错");
        assert_eq!(error.code, ErrorCode::StateFileUnreadable);
        assert_eq!(error.message, "状态文件读取失败，请稍后重试");
    }

    #[test]
    fn broken_json_reports_parse_failure() {
        let dir = TempDir::new();
        dir.write_raw("state.json", "{不是 JSON");
        let error = StateReader::new(dir.path())
            .read_state()
            .expect_err("解析失败应报错");
        assert_eq!(error.code, ErrorCode::StateFileUnreadable);
        assert_eq!(error.message, "状态文件解析失败，请稍后重试");
    }

    #[test]
    fn missing_anger_reports_specific_message() {
        let dir = TempDir::new();
        dir.write_json("state.json", &serde_json::json!({ "version": 1 }));
        let error = StateReader::new(dir.path())
            .read_state()
            .expect_err("缺怒气值应报错");
        assert_eq!(error.code, ErrorCode::StateFileUnreadable);
        assert_eq!(error.message, "状态文件缺少怒气值");
    }

    #[test]
    fn string_anger_is_rejected() {
        let dir = TempDir::new();
        dir.write_json(
            "state.json",
            &serde_json::json!({ "anger": "42", "version": 1 }),
        );
        let error = StateReader::new(dir.path())
            .read_state()
            .expect_err("字符串怒气值应报错");
        assert_eq!(error.message, "状态文件缺少怒气值");
    }

    #[test]
    fn online_requires_fresh_running_heartbeat() {
        let dir = TempDir::new();
        let reader = StateReader::new(dir.path());

        // 没有心跳文件
        assert!(!reader.is_online());

        dir.write_heartbeat(false, 0);
        assert!(!reader.is_online(), "running=false 应判离线");

        dir.write_heartbeat(true, 10_000);
        assert!(!reader.is_online(), "心跳超过 5 秒应判过期");

        dir.write_heartbeat(true, 0);
        assert!(reader.is_online());
    }

    #[test]
    fn empty_heartbeat_timestamp_is_offline() {
        let dir = TempDir::new();
        dir.write_json(
            "heartbeat.json",
            &serde_json::json!({ "schemaVersion": 1, "running": true }),
        );
        assert!(!StateReader::new(dir.path()).is_online());
    }

    #[test]
    fn state_round_trip_keeps_fields() {
        let dir = TempDir::new();
        dir.write_state(&state_json(55, 9, 8));
        let state = StateReader::new(dir.path()).read_state().unwrap();
        assert_eq!(state.anger, 55);
        assert_eq!(state.version, 9);
        assert_eq!(state.last_user_change_version, 8);
    }

    #[test]
    fn paths_point_into_data_dir() {
        let dir = TempDir::new();
        let reader = StateReader::new(dir.path());
        assert_eq!(reader.state_path(), dir.path().join("state.json"));
        assert_eq!(reader.heartbeat_path(), dir.path().join("heartbeat.json"));
    }
}
