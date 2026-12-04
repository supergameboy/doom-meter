//! 共享数据模型：字段名、枚举值与 TypeScript 版逐项兼容。
//!
//! 数据文件保持 camelCase（`updatedAt`、`lastUserActionAt`、`tierChanged` …），
//! MCP 线格式保持 snake_case（`tier_label`、`updated_at` …）。

use serde::{Deserialize, Serialize};

pub const MIN_ANGER: i32 = 0;
pub const MAX_ANGER: i32 = 100;

/// CALM/IRRITATED/ANGRY/FURIOUS/NUCLEAR 下界
pub const TIER_BOUNDS: [i32; 5] = [0, 20, 40, 60, 80];

pub const DECAY_GRACE_MS: u64 = 30_000;
pub const DECAY_TICK_MS: u64 = 60_000;
pub const DECAY_ZERO_THRESHOLD: i32 = 3;

pub const DEFAULT_DECAY_MODE: DecayMode = DecayMode::Step;
pub const DECAY_STEP_INTERVAL_MS: u64 = 5_000;
pub const DECAY_STEP_AMOUNT: i32 = 1;
pub const DECAY_STEP_GRACE_MS: u64 = 5_000;
pub const DECAY_STEP_HISTORY_MS: u64 = 60_000;

pub const MAX_HISTORY: usize = 100;
pub const TREND_WINDOW_MS: i64 = 5 * 60 * 1_000;
pub const TREND_DELTA: i32 = 5;

pub const HEARTBEAT_INTERVAL_MS: u64 = 1_000;
pub const HEARTBEAT_STALE_MS: u64 = 5_000;

pub const LOG_MAX_BYTES: u64 = 1024 * 1024;

pub const DEFAULT_HOTKEY: &str = "Control+Alt+Shift+Z";

/// 数据目录名：与产品显示名一致（%APPDATA%\<DATA_DIR_NAME>）
pub const DATA_DIR_NAME: &str = "用户彻底怒了";

pub const WINDOW_WIDTH: i32 = 180;
pub const WINDOW_HEIGHT: i32 = 260;
pub const SETTINGS_WIDTH: i32 = 320;
pub const SETTINGS_HEIGHT: i32 = 200;

pub const STEP_DELTA: i32 = 1;
pub const STEP_DELTA_FAST: i32 = 5;
pub const STEP_MERGE_MS: u64 = 500;
pub const CLICK_ANGER_DELTA: i32 = 5;

pub const TOAST_ERROR_MS: u64 = 2_500;
pub const TOAST_INFO_MS: u64 = 1_200;
pub const TOAST_DEDUP_MS: u64 = 10 * 60 * 1_000;

/// 滑条命中区纵向端点：顶部 y=36 → 100，底部 y=204 → 0
pub const SLIDER_TOP_Y: f32 = 36.0;
pub const SLIDER_BOTTOM_Y: f32 = 204.0;
/// 滑条元素在窗口内的顶边（命中区比映射区上下各多 4px）
pub const SLIDER_AREA_TOP_Y: f32 = 32.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Tier {
    #[serde(rename = "CALM")]
    Calm,
    #[serde(rename = "IRRITATED")]
    Irritated,
    #[serde(rename = "ANGRY")]
    Angry,
    #[serde(rename = "FURIOUS")]
    Furious,
    #[serde(rename = "NUCLEAR")]
    Nuclear,
}

impl Tier {
    pub fn label(self) -> &'static str {
        match self {
            Tier::Calm => "冷静",
            Tier::Irritated => "烦躁",
            Tier::Angry => "火大",
            Tier::Furious => "暴怒",
            Tier::Nuclear => "核爆",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChangeSource {
    Slider,
    Wheel,
    Key,
    Click,
    Hotkey,
    Zero,
    Decay,
    Restore,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DecayMode {
    Off,
    Slow,
    Standard,
    Fast,
    Step,
}

impl DecayMode {
    pub fn factor(self) -> f64 {
        match self {
            DecayMode::Off | DecayMode::Step => 1.0,
            DecayMode::Slow => 0.95,
            DecayMode::Standard => 0.85,
            DecayMode::Fast => 0.7,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            DecayMode::Off => "关",
            DecayMode::Slow => "慢 ×0.95",
            DecayMode::Standard => "标准 ×0.85",
            DecayMode::Fast => "快 ×0.70",
            DecayMode::Step => "步进 每5s -1",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Trend {
    Rising,
    Falling,
    Steady,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MoodEvent {
    pub at: String,
    pub from: i32,
    pub to: i32,
    pub source: ChangeSource,
    pub tier_changed: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MoodState {
    pub anger: i32,
    pub version: u64,
    pub updated_at: String,
    pub last_user_action_at: String,
    pub history: Vec<MoodEvent>,
    pub last_change_source: ChangeSource,
    pub last_user_change_version: u64,
}

impl Default for MoodState {
    fn default() -> Self {
        let now = now_iso();
        Self {
            anger: 0,
            version: 0,
            updated_at: now.clone(),
            last_user_action_at: now,
            history: Vec::new(),
            last_change_source: ChangeSource::Restore,
            last_user_change_version: 0,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    pub schema_version: u32,
    pub window_x: Option<i32>,
    pub window_y: Option<i32>,
    pub decay_mode: DecayMode,
    pub hotkey: String,
    pub visible: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            schema_version: 1,
            window_x: None,
            window_y: None,
            decay_mode: DEFAULT_DECAY_MODE,
            hotkey: DEFAULT_HOTKEY.to_string(),
            visible: true,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Heartbeat {
    pub schema_version: u32,
    pub heartbeat_at: String,
    pub running: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StateFile {
    #[serde(flatten)]
    pub state: MoodState,
    pub schema_version: u32,
}

/// 界面用快照（与 TS 的 MoodSnapshot 一致）
#[derive(Clone, Debug)]
pub struct MoodSnapshot {
    pub anger: i32,
    pub tier: Tier,
    pub version: u64,
    pub updated_at: String,
    pub last_user_action_at: String,
    pub idle_seconds: u64,
    pub trend: Trend,
}

/// MCP 线格式（snake_case）
#[derive(Clone, Debug, Serialize)]
pub struct MoodSnapshotWire {
    pub anger: i32,
    pub tier: Tier,
    pub tier_label: String,
    pub version: u64,
    pub updated_at: String,
    pub last_user_action_at: String,
    pub idle_seconds: u64,
    pub trend: Trend,
}

impl From<&MoodSnapshot> for MoodSnapshotWire {
    fn from(snapshot: &MoodSnapshot) -> Self {
        Self {
            anger: snapshot.anger,
            tier: snapshot.tier,
            tier_label: snapshot.tier.label().to_string(),
            version: snapshot.version,
            updated_at: snapshot.updated_at.clone(),
            last_user_action_at: snapshot.last_user_action_at.clone(),
            idle_seconds: snapshot.idle_seconds,
            trend: snapshot.trend,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct MoodEventWire {
    pub at: String,
    pub from: i32,
    pub to: i32,
    pub source: ChangeSource,
    pub tier_changed: bool,
}

impl From<&MoodEvent> for MoodEventWire {
    fn from(event: &MoodEvent) -> Self {
        Self {
            at: event.at.clone(),
            from: event.from,
            to: event.to,
            source: event.source,
            tier_changed: event.tier_changed,
        }
    }
}

/// 非有限数 → 0；四舍五入取整；钳制到 0–100
pub fn clamp_anger(value: f64) -> i32 {
    if !value.is_finite() {
        return MIN_ANGER;
    }
    value.round().clamp(MIN_ANGER as f64, MAX_ANGER as f64) as i32
}

pub fn tier_of(anger: i32) -> Tier {
    match clamp_anger(anger as f64) {
        v if v < 20 => Tier::Calm,
        v if v < 40 => Tier::Irritated,
        v if v < 60 => Tier::Angry,
        v if v < 80 => Tier::Furious,
        _ => Tier::Nuclear,
    }
}

pub fn is_tier_change(from: Tier, to: Tier) -> bool {
    from != to
}

/// 冷却结算：返回新值；None 表示不变。
pub fn decay_once(anger: i32, mode: DecayMode, idle_ms: Option<u64>) -> Option<i32> {
    if mode == DecayMode::Off {
        return None;
    }
    let grace = if mode == DecayMode::Step {
        DECAY_STEP_GRACE_MS
    } else {
        DECAY_GRACE_MS
    };
    if let Some(idle) = idle_ms {
        if idle < grace {
            return None;
        }
    }

    let current = clamp_anger(anger as f64);
    if current == 0 {
        return None;
    }

    if mode == DecayMode::Step {
        return Some((current - DECAY_STEP_AMOUNT).max(0));
    }

    let next = (current as f64 * mode.factor()).floor() as i32;
    let result = if next < DECAY_ZERO_THRESHOLD { 0 } else { next };
    if result == current {
        None
    } else {
        Some(result)
    }
}

/// 趋势：取最近 5 分钟内最早一条历史的 to 与当前值比较。
pub fn compute_trend(events: &[MoodEvent], current_anger: i32, now_ms: i64) -> Trend {
    let mut earliest: Option<&MoodEvent> = None;
    for event in events {
        let Some(at) = parse_iso_ms(&event.at) else {
            continue;
        };
        if now_ms - at > TREND_WINDOW_MS {
            break;
        }
        earliest = Some(event);
    }
    let Some(earliest) = earliest else {
        return Trend::Steady;
    };
    let delta = current_anger - earliest.to;
    if delta >= TREND_DELTA {
        Trend::Rising
    } else if delta <= -TREND_DELTA {
        Trend::Falling
    } else {
        Trend::Steady
    }
}

pub fn value_from_y(y: f32) -> i32 {
    if !y.is_finite() {
        return 0;
    }
    let ratio = (SLIDER_BOTTOM_Y - y) / (SLIDER_BOTTOM_Y - SLIDER_TOP_Y);
    clamp_anger((ratio * 100.0) as f64)
}

pub fn y_from_value(value: i32) -> f32 {
    let clamped = clamp_anger(value as f64);
    (SLIDER_BOTTOM_Y - (clamped as f32 / 100.0) * (SLIDER_BOTTOM_Y - SLIDER_TOP_Y)).round()
}

fn fmt_iso(ms: i64) -> String {
    chrono::DateTime::<chrono::Utc>::from_timestamp_millis(ms)
        .unwrap_or_else(chrono::Utc::now)
        .format("%Y-%m-%dT%H:%M:%S%.3fZ")
        .to_string()
}

pub fn now_iso() -> String {
    fmt_iso(now_ms())
}

pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

pub fn parse_iso_ms(value: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|time| time.timestamp_millis())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiers_match_bounds() {
        assert_eq!(tier_of(0), Tier::Calm);
        assert_eq!(tier_of(19), Tier::Calm);
        assert_eq!(tier_of(20), Tier::Irritated);
        assert_eq!(tier_of(39), Tier::Irritated);
        assert_eq!(tier_of(40), Tier::Angry);
        assert_eq!(tier_of(60), Tier::Furious);
        assert_eq!(tier_of(80), Tier::Nuclear);
        assert_eq!(tier_of(100), Tier::Nuclear);
    }

    #[test]
    fn clamp_rounds_and_limits() {
        assert_eq!(clamp_anger(12.6), 13);
        assert_eq!(clamp_anger(-5.0), 0);
        assert_eq!(clamp_anger(180.0), 100);
        assert_eq!(clamp_anger(f64::NAN), 0);
    }

    #[test]
    fn decay_step_ignores_if_idle_too_short() {
        assert_eq!(decay_once(80, DecayMode::Step, Some(1000)), None);
        assert_eq!(decay_once(80, DecayMode::Step, Some(5000)), Some(79));
        assert_eq!(decay_once(0, DecayMode::Step, Some(60_000)), None);
    }

    #[test]
    fn decay_exponential_floors() {
        assert_eq!(decay_once(80, DecayMode::Standard, Some(60_000)), Some(68));
        assert_eq!(decay_once(3, DecayMode::Standard, Some(60_000)), Some(0));
    }

    #[test]
    fn slider_mapping_roundtrip() {
        assert_eq!(value_from_y(SLIDER_TOP_Y), 100);
        assert_eq!(value_from_y(SLIDER_BOTTOM_Y), 0);
        assert_eq!(value_from_y(120.0), 50);
        assert_eq!(y_from_value(100), SLIDER_TOP_Y);
        assert_eq!(y_from_value(0), SLIDER_BOTTOM_Y);
    }

    #[test]
    fn trend_uses_earliest_in_window() {
        let now = now_ms();
        let events = vec![
            MoodEvent {
                at: fmt_iso(now - 10_000),
                from: 90,
                to: 95,
                source: ChangeSource::Slider,
                tier_changed: true,
            },
            MoodEvent {
                at: fmt_iso(now - 60_000),
                from: 60,
                to: 70,
                source: ChangeSource::Slider,
                tier_changed: true,
            },
        ];
        assert_eq!(compute_trend(&events, 90, now), Trend::Rising);
        assert_eq!(compute_trend(&events, 70, now), Trend::Steady);
    }
}
