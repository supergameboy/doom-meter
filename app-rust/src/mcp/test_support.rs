//! 单元测试夹具：临时数据目录 + 状态/心跳文件构造。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde_json::{json, Value};

use crate::model::{now_ms, MoodEvent};

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// 临时数据目录，Drop 时递归删除
pub struct TempDir {
    path: PathBuf,
}

impl TempDir {
    pub fn new() -> Self {
        let unique = format!(
            "doom-meter-mcp-{}-{}-{}",
            std::process::id(),
            now_ms(),
            COUNTER.fetch_add(1, Ordering::SeqCst)
        );
        let path = std::env::temp_dir().join(unique);
        std::fs::create_dir_all(&path).expect("创建临时目录失败");
        Self { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn write_raw(&self, name: &str, content: &str) {
        std::fs::write(self.path.join(name), content).expect("写入测试文件失败");
    }

    pub fn write_json(&self, name: &str, value: &Value) {
        self.write_raw(
            name,
            &serde_json::to_string(value).expect("序列化测试文件失败"),
        );
    }

    pub fn write_state(&self, state: &Value) {
        self.write_json("state.json", state);
    }

    /// `age_ms` 表示心跳时间距今多久
    pub fn write_heartbeat(&self, running: bool, age_ms: i64) {
        self.write_json(
            "heartbeat.json",
            &json!({
                "schemaVersion": 1,
                "heartbeatAt": iso_at(now_ms() - age_ms),
                "running": running
            }),
        );
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// 延迟写入状态文件，模拟用户操作
pub fn write_state_after(dir: &Path, delay_ms: u64, state: &Value) {
    let path = dir.join("state.json");
    let payload = serde_json::to_string(state).expect("序列化状态失败");
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(delay_ms));
        let _ = std::fs::write(path, payload);
    });
}

/// 无历史的状态文件
pub fn state_json(anger: i32, version: u64, last_user_change_version: u64) -> Value {
    state_json_with_history(anger, version, last_user_change_version, Vec::new())
}

/// 带历史的状态文件（history 按时间倒序存放，与产品一致）
pub fn state_json_with_history(
    anger: i32,
    version: u64,
    last_user_change_version: u64,
    history: Vec<Value>,
) -> Value {
    let now = iso_at(now_ms());
    json!({
        "schemaVersion": 1,
        "anger": anger,
        "version": version,
        "updatedAt": now,
        "lastUserActionAt": now,
        "history": history,
        "lastChangeSource": "slider",
        "lastUserChangeVersion": last_user_change_version
    })
}

/// 一条历史事件（`at_ms` 为绝对毫秒时间戳）
pub fn event_json(from: i32, to: i32, at_ms: i64) -> Value {
    let event = MoodEvent {
        at: iso_at(at_ms),
        from,
        to,
        source: crate::model::ChangeSource::Slider,
        tier_changed: from / 20 != to / 20,
    };
    serde_json::to_value(event).expect("序列化事件失败")
}

/// 毫秒时间戳 → 与 TS `toISOString()` 同形状的字符串
pub fn iso_at(ms: i64) -> String {
    chrono::DateTime::<chrono::Utc>::from_timestamp_millis(ms)
        .unwrap_or_else(chrono::Utc::now)
        .format("%Y-%m-%dT%H:%M:%S%.3fZ")
        .to_string()
}
