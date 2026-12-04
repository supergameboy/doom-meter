//! 数据目录、配置文件与状态文件读写：与 TypeScript 版 infra 层逐项对齐。
//!
//! 文件格式与旧版字节级兼容：camelCase 字段、JSON 2 空格缩进、ISO 毫秒 Z 时间戳，
//! state.json 的键序保持 `schemaVersion` 在前（与 `{ schemaVersion: 1, ...state }` 一致）。
//! 写入走「临时文件 + rename」原子写，EPERM/EBUSY/EACCES 重试 3×20ms；
//! 读取解析失败重试 3×20ms，仍失败则备份 `*.corrupt.<时间戳>` 并返回 None。

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde_json::{json, Value};

use crate::log::log_event;
use crate::model::{
    clamp_anger, now_iso, parse_iso_ms, ChangeSource, Config, DecayMode, Heartbeat, MoodEvent,
    MoodState, DATA_DIR_NAME,
};

const WRITE_RETRY_COUNT: u32 = 3;
const WRITE_RETRY_DELAY_MS: u64 = 20;
const READ_RETRY_COUNT: u32 = 3;
const READ_RETRY_DELAY_MS: u64 = 20;

static WRITE_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// 数据目录：优先 `DOOM_METER_DATA_DIR`，否则 `%APPDATA%\<DATA_DIR_NAME>`
pub fn data_dir() -> PathBuf {
    if let Some(value) = non_empty_env("DOOM_METER_DATA_DIR") {
        return PathBuf::from(value);
    }
    if let Some(appdata) = non_empty_env("APPDATA") {
        return PathBuf::from(appdata).join(DATA_DIR_NAME);
    }
    std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join(DATA_DIR_NAME)
}

pub fn ensure_data_dir() -> Result<PathBuf, String> {
    let dir = data_dir();
    if let Err(error) = fs::create_dir_all(&dir) {
        let message = format!("创建数据目录失败: {error}");
        log_event("DATA_DIR_UNWRITABLE", &message);
        return Err(message);
    }
    Ok(dir)
}

pub fn config_path() -> PathBuf {
    data_dir().join("config.json")
}

pub fn state_path() -> PathBuf {
    data_dir().join("state.json")
}

pub fn heartbeat_path() -> PathBuf {
    data_dir().join("heartbeat.json")
}

/// 读取配置：缺失或损坏回落默认值，并把默认值写回磁盘
pub fn load_config() -> Config {
    let path = config_path();
    let existed = path.exists();
    match read_json_safe(&path) {
        Some(raw) => validate_config(&raw),
        None => {
            let config = Config::default();
            if existed {
                log_event("CONFIG_CORRUPT", "配置文件损坏，已回落到默认值");
            }
            // 写入失败由 write_json_atomic 记日志，这里不重复记
            let _ = save_config(&config);
            config
        }
    }
}

pub fn save_config(config: &Config) -> Result<(), String> {
    let value = serde_json::to_value(config).map_err(|error| error.to_string())?;
    write_json_atomic(&config_path(), &value, "CONFIG_WRITE_FAILED")
}

/// 读取 state.json：缺失返回 None；校验失败返回 None 并记日志
pub fn read_state() -> Option<MoodState> {
    let raw = read_json_safe(&state_path())?;
    let state = validate_state(&raw);
    if state.is_none() {
        log_event("STATE_FILE_UNREADABLE", "phase=restore");
    }
    state
}

pub fn write_state(state: &MoodState) -> Result<(), String> {
    // 键序与 `{ schemaVersion: 1, ...state }` 一致，保证与旧版字节级可比
    let payload = json!({
        "schemaVersion": 1u32,
        "anger": state.anger,
        "version": state.version,
        "updatedAt": state.updated_at,
        "lastUserActionAt": state.last_user_action_at,
        "history": state.history,
        "lastChangeSource": state.last_change_source,
        "lastUserChangeVersion": state.last_user_change_version,
    });
    write_json_atomic(&state_path(), &payload, "STATE_WRITE_FAILED")
}

pub fn write_heartbeat(running: bool) -> Result<(), String> {
    let heartbeat = Heartbeat {
        schema_version: 1,
        heartbeat_at: now_iso(),
        running,
    };
    let value = serde_json::to_value(&heartbeat).map_err(|error| error.to_string())?;
    // 心跳每秒一次，内容只有时间戳，允许读取方在写入瞬间读到不完整 JSON
    //（边车对心跳读取失败的处理是“本轮判离线”，下一秒自然恢复）。
    // 这里直接覆写，避免每秒一次的临时文件 + rename 被安全软件拖到 10ms 级。
    write_json_in_place(&heartbeat_path(), &value, "STATE_WRITE_FAILED")
}

/// 直接截断覆写；仅用于 heartbeat 这类高频、可容忍单次读失败的小文件。
fn write_json_in_place(path: &Path, value: &Value, error_code: &str) -> Result<(), String> {
    let payload = serde_json::to_string_pretty(value).map_err(|error| error.to_string())?;
    if let Some(dir) = path.parent() {
        if let Err(error) = fs::create_dir_all(dir) {
            let message = format!("创建目录失败: {error}");
            log_event(error_code, &message);
            return Err(message);
        }
    }
    if let Err(error) = fs::write(path, payload) {
        let message = format!("写入失败: {} ({error})", file_label(path));
        log_event(error_code, &message);
        return Err(message);
    }
    Ok(())
}

/// 临时文件 + rename 原子写；可重试错误（EPERM/EBUSY/EACCES）重试 3×20ms
pub(crate) fn write_json_atomic(
    path: &Path,
    value: &Value,
    error_code: &str,
) -> Result<(), String> {
    let payload = serde_json::to_string_pretty(value).map_err(|error| error.to_string())?;
    let dir = path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let file_name = file_label(path);
    let sequence = WRITE_SEQUENCE.fetch_add(1, Ordering::SeqCst) + 1;
    let tmp = dir.join(format!(
        "{file_name}.{}.{}.tmp",
        std::process::id(),
        sequence
    ));

    let mut last_error = String::from("unknown");
    for attempt in 0..=WRITE_RETRY_COUNT {
        let result = (|| -> std::io::Result<()> {
            fs::create_dir_all(&dir)?;
            fs::write(&tmp, &payload)?;
            fs::rename(&tmp, path)?;
            Ok(())
        })();
        match result {
            Ok(()) => return Ok(()),
            Err(error) => {
                let retryable = is_retryable(&error);
                last_error = error.to_string();
                if !retryable || attempt == WRITE_RETRY_COUNT {
                    break;
                }
                std::thread::sleep(Duration::from_millis(WRITE_RETRY_DELAY_MS));
            }
        }
    }

    let _ = fs::remove_file(&tmp);
    let message = format!("写入失败: {file_name} ({last_error})");
    log_event(error_code, &message);
    Err(message)
}

fn read_json_safe(path: &Path) -> Option<Value> {
    let mut raw = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
        Err(error) => {
            log_event(
                "STATE_FILE_UNREADABLE",
                &format!("读取失败: {} ({error})", file_label(path)),
            );
            return None;
        }
    };

    for attempt in 0..=READ_RETRY_COUNT {
        match serde_json::from_str::<Value>(&raw) {
            Ok(value) => return Some(value),
            Err(_) if attempt == READ_RETRY_COUNT => {
                backup_corrupt(path, &raw);
                return None;
            }
            Err(_) => {
                std::thread::sleep(Duration::from_millis(READ_RETRY_DELAY_MS));
                // 文件此刻不可读时保持最后一次内容继续重试
                if let Ok(text) = fs::read_to_string(path) {
                    raw = text;
                }
            }
        }
    }
    None
}

fn backup_corrupt(path: &Path, raw: &str) {
    let stamp = now_iso().replace([':', '.'], "-");
    let backup = path.with_file_name(format!(
        "{}.corrupt.{stamp}.json",
        path.file_stem().and_then(OsStr::to_str).unwrap_or("state")
    ));
    let _ = fs::write(backup, raw);
}

/// Windows：5=拒绝访问、32=共享冲突、33=锁冲突，另有 PermissionDenied
fn is_retryable(error: &std::io::Error) -> bool {
    if error.kind() == std::io::ErrorKind::PermissionDenied {
        return true;
    }
    matches!(error.raw_os_error(), Some(5) | Some(32) | Some(33))
}

fn file_label(path: &Path) -> String {
    path.file_name()
        .and_then(OsStr::to_str)
        .unwrap_or("state.json")
        .to_string()
}

fn non_empty_env(key: &str) -> Option<std::ffi::OsString> {
    let value = std::env::var_os(key)?;
    if value.is_empty() {
        return None;
    }
    Some(value)
}

fn validate_config(raw: &Value) -> Config {
    let defaults = Config::default();
    let source = raw.as_object();

    let number_at =
        |key: &str| -> Option<f64> { source.and_then(|map| map.get(key)).and_then(Value::as_f64) };
    let window_x = number_at("windowX").map(|value| value.round() as i32);
    let window_y = number_at("windowY").map(|value| value.round() as i32);
    let has_position = window_x.is_some() && window_y.is_some();

    let decay_mode = source
        .and_then(|map| map.get("decayMode"))
        .and_then(Value::as_str)
        .and_then(parse_decay_mode)
        .unwrap_or(defaults.decay_mode);

    let hotkey = match source
        .and_then(|map| map.get("hotkey"))
        .and_then(Value::as_str)
    {
        Some(text) if !text.trim().is_empty() => text.trim().to_string(),
        _ => defaults.hotkey.clone(),
    };

    let visible = source
        .and_then(|map| map.get("visible"))
        .and_then(Value::as_bool)
        .unwrap_or(defaults.visible);

    Config {
        schema_version: 1,
        window_x: if has_position { window_x } else { None },
        window_y: if has_position { window_y } else { None },
        decay_mode,
        hotkey,
        visible,
    }
}

fn validate_state(raw: &Value) -> Option<MoodState> {
    let source = raw.as_object()?;

    let anger = source.get("anger").and_then(Value::as_f64)?;
    let version = source.get("version").and_then(Value::as_f64)?;
    if version < 0.0 {
        return None;
    }
    let version = version.floor() as u64;

    let now = now_iso();
    let timestamp = |key: &str| -> String {
        match source.get(key).and_then(Value::as_str) {
            Some(text) if parse_iso_ms(text).is_some() => text.to_string(),
            _ => now.clone(),
        }
    };
    let updated_at = timestamp("updatedAt");
    let last_user_action_at = timestamp("lastUserActionAt");

    let history: Vec<MoodEvent> = source
        .get("history")
        .and_then(Value::as_array)
        .map(|events| events.iter().filter_map(validate_event).collect())
        .unwrap_or_default();

    let last_change_source = source
        .get("lastChangeSource")
        .and_then(Value::as_str)
        .and_then(parse_change_source)
        .unwrap_or(ChangeSource::Restore);

    let last_user_change_version = match source.get("lastUserChangeVersion").and_then(Value::as_f64)
    {
        Some(value) if value >= 0.0 => value.floor() as u64,
        _ => version,
    };

    Some(MoodState {
        anger: clamp_anger(anger),
        version,
        updated_at,
        last_user_action_at,
        history,
        last_change_source,
        last_user_change_version,
    })
}

fn validate_event(raw: &Value) -> Option<MoodEvent> {
    let source = raw.as_object()?;
    let at = source.get("at").and_then(Value::as_str)?;
    parse_iso_ms(at)?;
    let from = source.get("from").and_then(Value::as_f64)?;
    let to = source.get("to").and_then(Value::as_f64)?;
    let source_kind = source
        .get("source")
        .and_then(Value::as_str)
        .and_then(parse_change_source)?;
    Some(MoodEvent {
        at: at.to_string(),
        from: clamp_anger(from),
        to: clamp_anger(to),
        source: source_kind,
        tier_changed: source.get("tierChanged").and_then(Value::as_bool) == Some(true),
    })
}

fn parse_change_source(value: &str) -> Option<ChangeSource> {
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

fn parse_decay_mode(value: &str) -> Option<DecayMode> {
    match value {
        "off" => Some(DecayMode::Off),
        "slow" => Some(DecayMode::Slow),
        "standard" => Some(DecayMode::Standard),
        "fast" => Some(DecayMode::Fast),
        "step" => Some(DecayMode::Step),
        _ => None,
    }
}

#[cfg(test)]
pub(crate) static TEST_ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// 测试用临时数据目录：持锁期间改写 `DOOM_METER_DATA_DIR`，用例之间串行
#[cfg(test)]
pub(crate) struct TempDataDir {
    pub path: PathBuf,
    _guard: std::sync::MutexGuard<'static, ()>,
}

#[cfg(test)]
impl Drop for TempDataDir {
    fn drop(&mut self) {
        std::env::remove_var("DOOM_METER_DATA_DIR");
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[cfg(test)]
pub(crate) fn temp_data_dir(tag: &str) -> TempDataDir {
    let guard = TEST_ENV_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or_default();
    let path =
        std::env::temp_dir().join(format!("doom-meter-{tag}-{}-{nanos}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).expect("创建临时数据目录");
    std::env::set_var("DOOM_METER_DATA_DIR", &path);
    TempDataDir {
        path,
        _guard: guard,
    }
}

#[cfg(test)]
fn corrupt_files(dir: &Path, stem: &str) -> Vec<PathBuf> {
    let prefix = format!("{stem}.corrupt.");
    let mut found: Vec<PathBuf> = fs::read_dir(dir)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .filter(|path| {
                    path.file_name()
                        .and_then(OsStr::to_str)
                        .map(|name| name.starts_with(&prefix) && name.ends_with(".json"))
                        .unwrap_or(false)
                })
                .collect()
        })
        .unwrap_or_default();
    found.sort();
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::DEFAULT_HOTKEY;

    #[test]
    fn paths_follow_env_override() {
        let dir = temp_data_dir("paths");
        assert_eq!(data_dir(), dir.path);
        assert_eq!(config_path(), dir.path.join("config.json"));
        assert_eq!(state_path(), dir.path.join("state.json"));
        assert_eq!(heartbeat_path(), dir.path.join("heartbeat.json"));
        assert_eq!(ensure_data_dir().unwrap(), dir.path);
    }

    #[test]
    fn missing_config_writes_defaults() {
        let dir = temp_data_dir("config-default");
        let config = load_config();
        assert_eq!(config.schema_version, 1);
        assert_eq!(config.decay_mode, DecayMode::Step);
        assert_eq!(config.hotkey, DEFAULT_HOTKEY);
        assert!(config.visible);
        assert_eq!(config.window_x, None);
        assert_eq!(config.window_y, None);

        let text = fs::read_to_string(dir.path.join("config.json")).expect("config.json 已落盘");
        assert!(
            text.starts_with("{\n  \"schemaVersion\": 1,\n  \"windowX\": null,"),
            "config.json 格式不符:\n{text}"
        );
    }

    #[test]
    fn corrupt_config_backs_up_and_falls_back() {
        let dir = temp_data_dir("config-corrupt");
        let path = dir.path.join("config.json");
        fs::write(&path, "{ 坏掉的 json").expect("写坏文件");

        let config = load_config();
        assert_eq!(config.decay_mode, DecayMode::Step);
        assert_eq!(config.hotkey, DEFAULT_HOTKEY);

        let backups = corrupt_files(&dir.path, "config");
        assert_eq!(backups.len(), 1, "应留一份 corrupt 备份");
        assert_eq!(fs::read_to_string(&backups[0]).unwrap(), "{ 坏掉的 json");
        let saved = fs::read_to_string(&path).expect("默认值已回写");
        assert!(saved.contains("\"schemaVersion\": 1"), "{saved}");
    }

    #[test]
    fn config_validation_sanitizes_fields() {
        let dir = temp_data_dir("config-validate");
        let path = dir.path.join("config.json");

        fs::write(
            &path,
            r#"{"schemaVersion":9,"windowX":10.6,"windowY":"nope","decayMode":"turbo","hotkey":"   ","visible":false}"#,
        )
        .unwrap();
        let config = load_config();
        assert_eq!(config.schema_version, 1);
        assert_eq!(config.window_x, None, "只有一个坐标不成立");
        assert_eq!(config.window_y, None);
        assert_eq!(config.decay_mode, DecayMode::Step);
        assert_eq!(config.hotkey, DEFAULT_HOTKEY);
        assert!(!config.visible);

        fs::write(
            &path,
            r#"{"windowX":12.4,"windowY":-30.6,"decayMode":"fast","hotkey":" Control+Alt+Q ","visible":true}"#,
        )
        .unwrap();
        let config = load_config();
        assert_eq!(config.window_x, Some(12));
        assert_eq!(config.window_y, Some(-31));
        assert_eq!(config.decay_mode, DecayMode::Fast);
        assert_eq!(config.hotkey, "Control+Alt+Q");
        assert!(config.visible);
    }

    #[test]
    fn save_config_roundtrip() {
        let _dir = temp_data_dir("config-save");
        let config = Config {
            window_x: Some(320),
            window_y: Some(180),
            decay_mode: DecayMode::Off,
            hotkey: "Control+Shift+Q".to_string(),
            ..Config::default()
        };
        save_config(&config).expect("保存配置");
        let reloaded = load_config();
        assert_eq!(reloaded.window_x, Some(320));
        assert_eq!(reloaded.window_y, Some(180));
        assert_eq!(reloaded.decay_mode, DecayMode::Off);
        assert_eq!(reloaded.hotkey, "Control+Shift+Q");
    }

    #[test]
    fn state_roundtrip_keeps_field_order() {
        let dir = temp_data_dir("state-roundtrip");
        let mut state = MoodState::default();
        state.anger = 42;
        state.version = 5;
        state.last_change_source = ChangeSource::Wheel;
        state.last_user_change_version = 5;
        state.history = vec![MoodEvent {
            at: state.updated_at.clone(),
            from: 40,
            to: 42,
            source: ChangeSource::Wheel,
            tier_changed: true,
        }];

        write_state(&state).expect("写 state.json");
        let text = fs::read_to_string(dir.path.join("state.json")).expect("state.json");
        assert!(
            text.starts_with("{\n  \"schemaVersion\": 1,\n  \"anger\": 42,\n  \"version\": 5,"),
            "state.json 键序不符:\n{text}"
        );
        assert!(text.contains("\"lastChangeSource\": \"wheel\""), "{text}");

        let loaded = read_state().expect("读回状态");
        assert_eq!(loaded.anger, 42);
        assert_eq!(loaded.version, 5);
        assert_eq!(loaded.last_change_source, ChangeSource::Wheel);
        assert_eq!(loaded.last_user_change_version, 5);
        assert_eq!(loaded.history.len(), 1);
        assert!(loaded.history[0].tier_changed);
        assert_eq!(loaded.updated_at, state.updated_at);
    }

    #[test]
    fn state_reader_fills_missing_fields() {
        let dir = temp_data_dir("state-partial");
        fs::write(
            dir.path.join("state.json"),
            r#"{"anger":180,"version":2.7,"lastChangeSource":"bogus","history":[{"at":"nope","from":1,"to":2,"source":"click","tierChanged":true},{"at":"2026-12-03T00:00:00.000Z","from":10,"to":20,"source":"click"}]}"#,
        )
        .unwrap();

        let state = read_state().expect("应能校验通过");
        assert_eq!(state.anger, 100, "怒气钳制到 100");
        assert_eq!(state.version, 2, "版本向下取整");
        assert_eq!(state.last_change_source, ChangeSource::Restore);
        assert_eq!(state.last_user_change_version, 2, "缺失时回落到 version");
        assert_eq!(state.history.len(), 1, "时间不可解析的历史被丢弃");
        assert_eq!((state.history[0].from, state.history[0].to), (10, 20));
        assert!(!state.history[0].tier_changed);
        assert!(parse_iso_ms(&state.updated_at).is_some());
        assert!(parse_iso_ms(&state.last_user_action_at).is_some());
    }

    #[test]
    fn state_reader_rejects_invalid_core_fields() {
        let dir = temp_data_dir("state-invalid");
        let path = dir.path.join("state.json");

        fs::write(&path, r#"{"anger":"hot","version":1}"#).unwrap();
        assert!(read_state().is_none());

        fs::write(&path, "{broken").unwrap();
        assert!(read_state().is_none());
        assert_eq!(corrupt_files(&dir.path, "state").len(), 1);

        fs::write(&path, r#"{"anger":10,"version":-1}"#).unwrap();
        assert!(read_state().is_none(), "负版本号视为损坏");
    }

    #[test]
    fn state_reader_returns_none_when_missing() {
        let _dir = temp_data_dir("state-missing");
        assert!(read_state().is_none());
    }

    #[test]
    fn heartbeat_writes_running_flag() {
        let dir = temp_data_dir("heartbeat");
        write_heartbeat(true).expect("写 heartbeat");
        let text = fs::read_to_string(dir.path.join("heartbeat.json")).expect("heartbeat.json");
        assert!(
            text.starts_with("{\n  \"schemaVersion\": 1,\n  \"heartbeatAt\": \""),
            "heartbeat.json 格式不符:\n{text}"
        );
        assert!(text.contains("\"running\": true"), "{text}");

        write_heartbeat(false).expect("写 heartbeat");
        let text = fs::read_to_string(dir.path.join("heartbeat.json")).expect("heartbeat.json");
        assert!(text.contains("\"running\": false"), "{text}");
    }
}
