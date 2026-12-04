//! 文件日志：1MB 轮转；只记事件与错误码，不记录怒气明细与输入内容。
//!
//! 行格式与旧版一致：`{"at":"<ISO 毫秒 Z>","level":"...","event":"<错误码>","message":"..."}`。
//! 日志写入自身失败时静默丢弃，绝不阻塞主流程。

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::json;

use crate::config::data_dir;
use crate::model::{now_iso, LOG_MAX_BYTES};

/// 记录一条事件；`code` 为事件名或错误码（如 `STATE_WRITE_FAILED`）
pub fn log_event(code: &str, message: &str) {
    let path = log_file_path();
    let line = json!({
        "at": now_iso(),
        "level": level_for(code),
        "event": code,
        "message": message,
    });
    let Ok(mut line) = serde_json::to_string(&line) else {
        return;
    };
    line.push('\n');
    let _ = append_line(&path, &line);
}

fn log_file_path() -> PathBuf {
    data_dir().join("logs").join("main.log")
}

fn append_line(path: &Path, line: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    rotate_if_needed(path);
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    file.write_all(line.as_bytes())
}

fn rotate_if_needed(path: &Path) {
    let Ok(metadata) = fs::metadata(path) else {
        return;
    };
    if metadata.len() < LOG_MAX_BYTES {
        return;
    }
    let mut backup = path.as_os_str().to_os_string();
    backup.push(".1");
    let _ = fs::rename(path, PathBuf::from(backup));
}

/// 错误码按后缀归到 error，其余按 info；旧版 error/warn 的区分在单入口下用后缀近似
fn level_for(code: &str) -> &'static str {
    let upper = code.to_ascii_uppercase();
    const ERROR_SUFFIXES: [&str; 5] = ["FAILED", "CORRUPT", "UNREADABLE", "UNAVAILABLE", "ERROR"];
    if ERROR_SUFFIXES.iter().any(|suffix| upper.ends_with(suffix)) {
        "error"
    } else {
        "info"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::temp_data_dir;

    #[test]
    fn writes_json_line_with_code() {
        let dir = temp_data_dir("log-write");
        log_event("app-start", "version=0.1.0");
        let text = fs::read_to_string(dir.path.join("logs").join("main.log")).expect("main.log");
        assert!(text.ends_with('\n'));
        let value: serde_json::Value = serde_json::from_str(text.trim_end()).expect("合法 JSON 行");
        assert_eq!(value["event"], "app-start");
        assert_eq!(value["message"], "version=0.1.0");
        assert_eq!(value["level"], "info");
        assert!(crate::model::parse_iso_ms(value["at"].as_str().unwrap()).is_some());
    }

    #[test]
    fn error_codes_are_logged_as_error_level() {
        let dir = temp_data_dir("log-level");
        log_event("STATE_WRITE_FAILED", "写入失败: state.json");
        let text = fs::read_to_string(dir.path.join("logs").join("main.log")).expect("main.log");
        assert!(text.contains("\"level\":\"error\""), "{text}");
    }

    #[test]
    fn rotates_when_reaching_one_megabyte() {
        let dir = temp_data_dir("log-rotate");
        let logs = dir.path.join("logs");
        fs::create_dir_all(&logs).unwrap();
        let path = logs.join("main.log");
        fs::write(&path, vec![b'x'; LOG_MAX_BYTES as usize]).unwrap();

        log_event("app-start", "rotate");
        let backup = logs.join("main.log.1");
        assert!(backup.exists(), "超限时应轮转到 main.log.1");
        assert_eq!(fs::metadata(&backup).unwrap().len(), LOG_MAX_BYTES);
        let fresh = fs::read_to_string(&path).expect("新的 main.log");
        assert!(fresh.contains("rotate"), "{fresh}");
    }
}
