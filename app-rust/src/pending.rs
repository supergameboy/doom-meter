//! 用户操作待推送队列：每次人工操作落一个独立小文件。
//!
//! Hook 侧按文件 rename 领取（`.claim`）后删除，天然避免多个 hook 并发推送重复内容；
//! 应用侧只追加、不改写，不会把已被领取的条目写回来。
//! 文件名固定为 `<13 位毫秒时间戳>-<pid>-<序号>.json`，内容含 `schemaVersion/at/anger/source`。

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::json;

use crate::config::{data_dir, write_json_atomic};
use crate::model::{now_ms, parse_iso_ms, MoodEvent};

const PENDING_LIMIT: usize = 200;

static SEQUENCE: AtomicU64 = AtomicU64::new(0);

pub fn pending_dir() -> PathBuf {
    data_dir().join("pending")
}

/// 写一条待推送记录；失败返回 Err（内部已记日志）
pub fn push_user_event(event: &MoodEvent) -> Result<(), String> {
    let dir = pending_dir();
    let stamp = parse_iso_ms(&event.at).unwrap_or_else(now_ms);
    let sequence = SEQUENCE.fetch_add(1, Ordering::SeqCst) + 1;
    let target = dir.join(format!(
        "{stamp:013}-{}-{sequence}.json",
        std::process::id()
    ));
    let payload = json!({
        "schemaVersion": 1u32,
        "at": event.at,
        "anger": event.to,
        "source": event.source,
    });

    write_json_atomic(&target, &payload, "STATE_WRITE_FAILED")?;
    prune(&dir);
    Ok(())
}

/// 队列过长时丢弃最旧的条目，避免长期不推送场景无限堆积
fn prune(dir: &PathBuf) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut names: Vec<String> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".json"))
        .collect();
    names.sort();
    if names.len() <= PENDING_LIMIT {
        return;
    }
    for name in names.iter().take(names.len() - PENDING_LIMIT) {
        let _ = fs::remove_file(dir.join(name));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::temp_data_dir;
    use crate::model::{now_iso, ChangeSource};

    fn list_names(dir: &PathBuf) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .expect("读取 pending 目录")
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    fn event_at(at: &str, from: i32, to: i32, source: ChangeSource) -> MoodEvent {
        MoodEvent {
            at: at.to_string(),
            from,
            to,
            source,
            tier_changed: true,
        }
    }

    #[test]
    fn file_name_and_payload_match_typescript() {
        let _dir = temp_data_dir("pending");
        let at = "2026-12-03T08:09:10.123Z";
        let event = event_at(at, 40, 43, ChangeSource::Click);
        push_user_event(&event).expect("push_user_event");

        let dir = pending_dir();
        let expected_payload = format!(
            "{{\n  \"schemaVersion\": 1,\n  \"at\": \"{at}\",\n  \"anger\": 43,\n  \"source\": \"click\"\n}}"
        );
        let name = list_names(&dir)
            .into_iter()
            .find(|name| {
                fs::read_to_string(dir.join(name))
                    .map(|raw| raw == expected_payload)
                    .unwrap_or(false)
            })
            .expect("应写入一条 anger=43 的记录");

        let stem = name.strip_suffix(".json").expect("以 .json 结尾");
        let parts: Vec<&str> = stem.split('-').collect();
        assert_eq!(parts.len(), 3, "文件名三段式: {name}");
        let expected_stamp = format!("{:013}", parse_iso_ms(at).unwrap());
        assert_eq!(parts[0], expected_stamp);
        assert_eq!(parts[0].len(), 13);
        assert_eq!(parts[1], std::process::id().to_string());
        assert!(parts[2].parse::<u64>().expect("序号是数字") >= 1);
    }

    #[test]
    fn sequence_increments_per_push() {
        let _dir = temp_data_dir("pending-seq");
        let at = now_iso();

        push_user_event(&event_at(&at, 1, 2, ChangeSource::Key)).unwrap();
        let first = new_files_after(&pending_dir(), &at, 2);
        push_user_event(&event_at(&at, 2, 3, ChangeSource::Key)).unwrap();
        let second = new_files_after(&pending_dir(), &at, 3);

        assert_eq!(first.len(), 1);
        assert_eq!(second.len(), 1);
        let first_seq = sequence_of(&first[0]);
        let second_seq = sequence_of(&second[0]);
        assert_eq!(second_seq, first_seq + 1, "序号逐条递增");
    }

    /// 目录里内容为指定 anger 的文件名（忽略并发写入的其它条目）
    fn new_files_after(dir: &PathBuf, at: &str, anger: i32) -> Vec<String> {
        let needle = format!("\"at\": \"{at}\",\n  \"anger\": {anger},");
        list_names(dir)
            .into_iter()
            .filter(|name| {
                fs::read_to_string(dir.join(name))
                    .map(|raw| raw.contains(&needle))
                    .unwrap_or(false)
            })
            .collect()
    }

    fn sequence_of(name: &str) -> u64 {
        name.strip_suffix(".json")
            .unwrap()
            .rsplit('-')
            .next()
            .unwrap()
            .parse()
            .unwrap()
    }

    #[test]
    fn invalid_timestamp_falls_back_to_now() {
        let _dir = temp_data_dir("pending-bad-at");
        push_user_event(&event_at("not-a-date", 0, 5, ChangeSource::Hotkey)).expect("仍应写入");
        let names = list_names(&pending_dir());
        assert_eq!(names.len(), 1);
        let stamp: i64 = names[0].split('-').next().unwrap().parse().unwrap();
        let now = now_ms();
        assert!((now - stamp).abs() < 60_000, "应回落到当前时间: {names:?}");
    }

    #[test]
    fn prune_keeps_newest_two_hundred() {
        let _dir = temp_data_dir("pending-prune");
        let dir = pending_dir();
        fs::create_dir_all(&dir).unwrap();
        for index in 0..205u64 {
            let at = format!("{:013}-{}-1.json", index, std::process::id());
            fs::write(dir.join(at), "{}").unwrap();
        }
        push_user_event(&event_at(&now_iso(), 1, 2, ChangeSource::Click)).expect("写入");
        let names = list_names(&dir);
        assert_eq!(names.len(), PENDING_LIMIT, "超过上限时丢弃最旧条目");
        assert!(!names.contains(&format!("{:013}-{}-1.json", 0, std::process::id())));
    }
}
