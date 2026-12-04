//! 状态中枢：与 TypeScript 版 `MoodStore` + `HistoryBuffer` 逐项对齐。
//!
//! 唯一状态源：所有变更从 `apply_change` / `apply_step` / `apply_decay` / `zero` 进入。
//! 历史按时间倒序（index 0 最新），最多 100 条；step 档冷却按分钟合并成一条历史；
//! 用户操作会先结算未完成的 decay 组。墙钟用 `model::now_iso`，单调时钟用 `Instant`。

use std::time::{Duration, Instant};

use crate::model::{
    clamp_anger, compute_trend, decay_once, is_tier_change, now_iso, now_ms, parse_iso_ms, tier_of,
    ChangeSource, DecayMode, MoodEvent, MoodSnapshot, MoodState, Tier, DECAY_STEP_HISTORY_MS,
    MAX_HISTORY, STEP_MERGE_MS,
};

/// 500ms 内同来源的步进合并窗口
struct PendingStep {
    from: i32,
    source: ChangeSource,
    deadline: Instant,
}

/// step 档冷却组：一段时间内的 -1 合并成一条历史
struct DecayGroup {
    from: i32,
    started_at: Instant,
}

pub struct MoodStore {
    anger: i32,
    version: u64,
    updated_at: String,
    last_user_action_at: String,
    last_user_action_mono: Instant,

    pending_slider_from: Option<i32>,
    pending_step: Option<PendingStep>,
    decay_group: Option<DecayGroup>,
    last_change_source: ChangeSource,
    last_user_change_version: u64,

    /// 时间倒序，最多 MAX_HISTORY 条
    history: Vec<MoodEvent>,
    /// 自上次 `take_user_events` 以来新增的用户操作事件（decay/restore 不计）
    user_events: Vec<MoodEvent>,
}

impl Default for MoodStore {
    fn default() -> Self {
        Self::new()
    }
}

impl MoodStore {
    pub fn new() -> Self {
        let now = now_iso();
        Self {
            anger: 0,
            version: 0,
            updated_at: now.clone(),
            last_user_action_at: now,
            last_user_action_mono: Instant::now(),
            pending_slider_from: None,
            pending_step: None,
            decay_group: None,
            last_change_source: ChangeSource::Restore,
            last_user_change_version: 0,
            history: Vec::new(),
            user_events: Vec::new(),
        }
    }

    /// 启动恢复：值 >0 时补一条 restore 历史（不广播，窗口尚未创建）
    pub fn restore(&mut self, state: &MoodState) {
        let now_iso = now_iso();
        self.anger = clamp_anger(state.anger as f64);
        self.version = state.version;
        self.updated_at = if parse_iso_ms(&state.updated_at).is_some() {
            state.updated_at.clone()
        } else {
            now_iso.clone()
        };
        self.last_user_action_at = if parse_iso_ms(&state.last_user_action_at).is_some() {
            state.last_user_action_at.clone()
        } else {
            now_iso.clone()
        };
        self.last_user_action_mono = Instant::now();
        self.history = restore_history(&state.history);
        self.last_change_source = state.last_change_source;
        self.last_user_change_version = state.last_user_change_version;
        if self.anger > 0 {
            self.push_event(self.anger, self.anger, ChangeSource::Restore, now_iso);
        }
    }

    pub fn snapshot(&self) -> MoodSnapshot {
        let idle_ms = self.last_user_action_mono.elapsed().as_millis() as u64;
        MoodSnapshot {
            anger: self.anger,
            tier: tier_of(self.anger),
            version: self.version,
            updated_at: self.updated_at.clone(),
            last_user_action_at: self.last_user_action_at.clone(),
            idle_seconds: idle_ms / 1000,
            trend: compute_trend(&self.history, self.anger, now_ms()),
        }
    }

    /// 当前怒气值。窗口每 40ms 判重绘时用这个轻量入口，
    /// 避免为了一个数字去克隆时间戳、解析整段历史。
    pub fn anger(&self) -> i32 {
        self.anger
    }

    /// 当前档位（由怒气值直接推导）
    pub fn tier(&self) -> Tier {
        tier_of(self.anger)
    }

    pub fn state(&self) -> MoodState {
        MoodState {
            anger: self.anger,
            version: self.version,
            updated_at: self.updated_at.clone(),
            last_user_action_at: self.last_user_action_at.clone(),
            history: self.history.clone(),
            last_change_source: self.last_change_source,
            last_user_change_version: self.last_user_change_version,
        }
    }

    /// 离散操作：点击/快捷键/归零立即写一条历史；slider 只更新并暂存起点
    pub fn apply_change(&mut self, value: i32, source: ChangeSource) -> MoodSnapshot {
        let next = clamp_anger(value as f64);
        let now = now_iso();
        self.touch_user_action(&now);
        self.flush_decay_group(&now);

        if next == self.anger {
            return self.snapshot();
        }

        let from = self.anger;
        self.anger = next;
        self.version += 1;
        self.updated_at = now.clone();
        self.last_change_source = source;
        self.last_user_change_version = self.version;

        if source == ChangeSource::Slider {
            if self.pending_slider_from.is_none() {
                self.pending_slider_from = Some(from);
            }
        } else {
            self.finalize_pending();
            self.push_event(from, next, source, now);
        }

        self.snapshot()
    }

    /// 步进：500ms 内同来源合并为一条历史
    pub fn apply_step(&mut self, delta: i32, source: ChangeSource) -> MoodSnapshot {
        let next = clamp_anger((self.anger + delta) as f64);
        let now = now_iso();
        self.touch_user_action(&now);
        self.flush_decay_group(&now);

        if next == self.anger {
            return self.snapshot();
        }

        let from = self.anger;
        if let Some(pending) = &self.pending_step {
            if pending.source != source {
                self.flush_step();
            }
        }
        let deadline = Instant::now() + Duration::from_millis(STEP_MERGE_MS);
        match &mut self.pending_step {
            Some(pending) => pending.deadline = deadline,
            None => {
                self.pending_step = Some(PendingStep {
                    from,
                    source,
                    deadline,
                })
            }
        }

        self.anger = next;
        self.version += 1;
        self.updated_at = now;
        self.last_change_source = source;
        self.last_user_change_version = self.version;

        self.snapshot()
    }

    /// 滑条松手：写一条 source=slider 的汇总历史
    pub fn commit_slider(&mut self) -> MoodSnapshot {
        if let Some(from) = self.pending_slider_from.take() {
            if from != self.anger {
                let at = now_iso();
                self.push_event(from, self.anger, ChangeSource::Slider, at);
            }
        }
        self.snapshot()
    }

    /// 退出前提交未完成的历史（滑条/步进窗口/未结算的 decay 组）
    pub fn flush_history(&mut self) {
        self.finalize_pending();
        let at = now_iso();
        self.flush_decay_group(&at);
    }

    /// 500ms 步进窗口到期：把窗口内累计的步进合并成一条历史
    pub fn flush_step(&mut self) {
        let Some(pending) = self.pending_step.take() else {
            return;
        };
        if pending.from != self.anger {
            let at = now_iso();
            self.push_event(pending.from, self.anger, pending.source, at);
        }
    }

    pub fn zero(&mut self) -> MoodSnapshot {
        self.apply_change(0, ChangeSource::Zero)
    }

    /// 冷却结算：不更新用户操作时间；无变化返回 None
    pub fn apply_decay(&mut self, mode: DecayMode) -> Option<MoodSnapshot> {
        let idle_ms = self.last_user_action_mono.elapsed().as_millis() as u64;
        let next = decay_once(self.anger, mode, Some(idle_ms))?;

        let from = self.anger;
        let now = now_iso();
        let now_mono = Instant::now();

        if mode != DecayMode::Step {
            self.flush_decay_group(&now);
        }

        self.anger = next;
        self.version += 1;
        self.updated_at = now.clone();
        self.last_change_source = ChangeSource::Decay;

        if mode == DecayMode::Step {
            // 每 5s -1：历史按分钟合并，避免把 100 条上限刷满
            if self.decay_group.is_none() {
                self.decay_group = Some(DecayGroup {
                    from,
                    started_at: now_mono,
                });
            }
            let group = self.decay_group.as_ref().expect("decay_group 刚刚初始化");
            let due_for_history = now_mono.saturating_duration_since(group.started_at)
                >= Duration::from_millis(DECAY_STEP_HISTORY_MS);
            if next == 0 || due_for_history {
                let group_from = group.from;
                self.push_event(group_from, next, ChangeSource::Decay, now);
                self.decay_group = if next == 0 {
                    None
                } else {
                    Some(DecayGroup {
                        from: next,
                        started_at: now_mono,
                    })
                };
            }
        } else {
            self.push_event(from, next, ChangeSource::Decay, now);
        }

        Some(self.snapshot())
    }

    /// 记录最后一次人工操作时间（拖动窗口不调用）
    pub fn mark_user_action(&mut self) {
        let now = now_iso();
        self.touch_user_action(&now);
    }

    /// 500ms 步进合并窗口的截止时间；main 用 SetTimer 在到期时调用 flush_step
    pub fn step_merge_deadline(&self) -> Option<Instant> {
        self.pending_step.as_ref().map(|pending| pending.deadline)
    }

    /// 取出自上次调用以来新增的用户操作历史（decay/restore 不计），用于写待推送队列
    pub fn take_user_events(&mut self) -> Vec<MoodEvent> {
        std::mem::take(&mut self.user_events)
    }

    fn touch_user_action(&mut self, at: &str) {
        self.last_user_action_at = at.to_string();
        self.last_user_action_mono = Instant::now();
    }

    fn push_event(&mut self, from: i32, to: i32, source: ChangeSource, at: String) {
        let event = MoodEvent {
            at,
            from,
            to,
            source,
            tier_changed: is_tier_change(tier_of(from), tier_of(to)),
        };
        self.history.insert(0, event.clone());
        if self.history.len() > MAX_HISTORY {
            self.history.truncate(MAX_HISTORY);
        }
        if source != ChangeSource::Decay && source != ChangeSource::Restore {
            self.user_events.push(event);
        }
    }

    /// 用户操作或退出前，把未结算的 step 冷却合并成一条历史
    fn flush_decay_group(&mut self, at: &str) {
        let Some(group) = self.decay_group.take() else {
            return;
        };
        if group.from != self.anger {
            self.push_event(group.from, self.anger, ChangeSource::Decay, at.to_string());
        }
    }

    fn finalize_pending(&mut self) {
        if let Some(from) = self.pending_slider_from.take() {
            if from != self.anger {
                let at = now_iso();
                self.push_event(from, self.anger, ChangeSource::Slider, at);
            }
        }
        self.flush_step();
    }
}

/// 恢复历史：丢弃时间不可解析的条目，按时间倒序，截到上限
fn restore_history(events: &[MoodEvent]) -> Vec<MoodEvent> {
    let mut restored: Vec<MoodEvent> = events
        .iter()
        .filter(|event| parse_iso_ms(&event.at).is_some())
        .cloned()
        .collect();
    restored.sort_by(|a, b| {
        let left = parse_iso_ms(&b.at).unwrap_or(0);
        let right = parse_iso_ms(&a.at).unwrap_or(0);
        left.cmp(&right)
    });
    restored.truncate(MAX_HISTORY);
    restored
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Tier;

    fn iso_at(ms: i64) -> String {
        chrono::DateTime::<chrono::Utc>::from_timestamp_millis(ms)
            .expect("合法时间戳")
            .format("%Y-%m-%dT%H:%M:%S%.3fZ")
            .to_string()
    }

    /// 直接给一个初始怒气，跳过 restore 带来的 restore 历史
    fn store_at(anger: i32) -> MoodStore {
        let mut store = MoodStore::new();
        store.anger = anger;
        store
    }

    fn backdate_user_action(store: &mut MoodStore, ms: u64) {
        store.last_user_action_mono = Instant::now()
            .checked_sub(Duration::from_millis(ms))
            .unwrap_or_else(Instant::now);
    }

    fn backdate_decay_group(store: &mut MoodStore, ms: u64) {
        let started_at = Instant::now()
            .checked_sub(Duration::from_millis(ms))
            .unwrap_or_else(Instant::now);
        store.decay_group.as_mut().expect("decay_group").started_at = started_at;
    }

    #[test]
    fn change_clamps_and_advances_version() {
        let mut store = store_at(10);
        let snapshot = store.apply_change(180, ChangeSource::Click);
        assert_eq!(snapshot.anger, 100);
        assert_eq!(snapshot.tier, Tier::Nuclear);
        assert_eq!(store.state().version, 1);
        assert_eq!(store.state().last_user_change_version, 1);
        assert_eq!(store.state().last_change_source, ChangeSource::Click);
        assert_eq!(store.history.len(), 1);
        assert!(store.history[0].tier_changed);
        assert_eq!(store.take_user_events().len(), 1);
    }

    #[test]
    fn same_value_change_keeps_version() {
        let mut store = store_at(10);
        let before = store.state();
        let snapshot = store.apply_change(10, ChangeSource::Click);
        assert_eq!(snapshot.anger, 10);
        assert_eq!(store.state().version, before.version);
        assert_eq!(
            store.state().last_user_change_version,
            before.last_user_change_version
        );
        assert!(store.history.is_empty());
        assert!(store.take_user_events().is_empty());
    }

    #[test]
    fn step_merges_within_window() {
        let mut store = store_at(10);
        store.apply_step(1, ChangeSource::Wheel);
        store.apply_step(1, ChangeSource::Wheel);
        assert_eq!(store.state().anger, 12);
        assert_eq!(store.state().version, 2);
        assert!(store.history.is_empty(), "窗口内不写历史");

        store.flush_step();
        assert_eq!(store.history.len(), 1);
        assert_eq!((store.history[0].from, store.history[0].to), (10, 12));
        assert_eq!(store.history[0].source, ChangeSource::Wheel);
        assert_eq!(store.step_merge_deadline(), None);
        assert_eq!(store.take_user_events().len(), 1);
    }

    #[test]
    fn step_deadline_is_refreshed_by_new_step() {
        let mut store = store_at(10);
        store.apply_step(1, ChangeSource::Wheel);
        let first = store.step_merge_deadline().expect("窗口截止时间");
        std::thread::sleep(Duration::from_millis(5));
        store.apply_step(1, ChangeSource::Wheel);
        let second = store.step_merge_deadline().expect("窗口截止时间");
        assert!(second > first, "新的步进要推迟窗口截止时间");
    }

    #[test]
    fn step_with_other_source_flushes_previous_window() {
        let mut store = store_at(10);
        store.apply_step(1, ChangeSource::Wheel);
        store.apply_step(1, ChangeSource::Key);
        assert_eq!(store.history.len(), 1, "换来源前先结算上一条");
        assert_eq!((store.history[0].from, store.history[0].to), (10, 11));
        assert_eq!(store.history[0].source, ChangeSource::Wheel);

        store.flush_step();
        assert_eq!(store.history.len(), 2);
        assert_eq!((store.history[0].from, store.history[0].to), (11, 12));
        assert_eq!(store.history[0].source, ChangeSource::Key);
    }

    #[test]
    fn slider_commits_single_aggregate_event() {
        let mut store = store_at(10);
        store.apply_change(30, ChangeSource::Slider);
        store.apply_change(50, ChangeSource::Slider);
        assert!(store.history.is_empty(), "拖动过程不写历史");
        assert_eq!(store.state().version, 2);

        let snapshot = store.commit_slider();
        assert_eq!(snapshot.anger, 50);
        assert_eq!(store.history.len(), 1);
        assert_eq!((store.history[0].from, store.history[0].to), (10, 50));
        assert_eq!(store.history[0].source, ChangeSource::Slider);
        assert_eq!(store.take_user_events().len(), 1);

        store.commit_slider();
        assert_eq!(store.history.len(), 1, "重复提交不重复写");
    }

    #[test]
    fn slider_is_finalized_by_discrete_change() {
        let mut store = store_at(10);
        store.apply_change(40, ChangeSource::Slider);
        store.apply_change(60, ChangeSource::Click);
        assert_eq!(store.history.len(), 2);
        assert_eq!((store.history[0].from, store.history[0].to), (40, 60));
        assert_eq!(store.history[0].source, ChangeSource::Click);
        // 与 TS 一致：finalizePending 在 anger 更新之后执行，滑条汇总写到「当前值」
        assert_eq!((store.history[1].from, store.history[1].to), (10, 60));
        assert_eq!(store.history[1].source, ChangeSource::Slider);
        assert!(store.pending_slider_from.is_none());
    }

    #[test]
    fn flush_history_finalizes_pending_windows() {
        let mut store = store_at(10);
        store.apply_change(30, ChangeSource::Slider);
        store.apply_step(1, ChangeSource::Wheel);
        assert!(store.history.is_empty(), "两类窗口都还没结算");

        store.flush_history();
        assert_eq!(store.history.len(), 2);
        assert_eq!(store.history[0].source, ChangeSource::Wheel);
        assert_eq!((store.history[0].from, store.history[0].to), (30, 31));
        assert_eq!(store.history[1].source, ChangeSource::Slider);
        assert_eq!((store.history[1].from, store.history[1].to), (10, 31));
        assert!(store.pending_step.is_none());
        assert!(store.pending_slider_from.is_none());
    }

    #[test]
    fn standard_decay_matches_eighty_to_sixty_eight() {
        let mut store = store_at(80);
        backdate_user_action(&mut store, 60_000);
        let snapshot = store.apply_decay(DecayMode::Standard).expect("冷却");
        assert_eq!(snapshot.anger, 68);
        assert_eq!(store.state().version, 1);
        assert_eq!(
            store.state().last_user_change_version,
            0,
            "decay 不推进用户版本"
        );
        assert_eq!(store.state().last_change_source, ChangeSource::Decay);
        assert_eq!(store.history.len(), 1);
        assert_eq!((store.history[0].from, store.history[0].to), (80, 68));
        assert!(store.history[0].tier_changed);
        assert!(store.take_user_events().is_empty());
    }

    #[test]
    fn exponential_decay_respects_grace_and_zero_threshold() {
        let mut store = store_at(80);
        backdate_user_action(&mut store, 5_000);
        assert!(
            store.apply_decay(DecayMode::Slow).is_none(),
            "未过 30s 冷却门槛"
        );

        store.anger = 3;
        backdate_user_action(&mut store, 60_000);
        let snapshot = store.apply_decay(DecayMode::Slow).expect("冷却");
        assert_eq!(snapshot.anger, 0, "低于阈值直接归零");
    }

    #[test]
    fn step_decay_merges_history_by_minute() {
        let mut store = store_at(10);
        backdate_user_action(&mut store, 60_000);
        assert_eq!(store.apply_decay(DecayMode::Step).expect("冷却").anger, 9);
        assert!(store.history.is_empty(), "分钟内先不写历史");
        assert_eq!(store.apply_decay(DecayMode::Step).expect("冷却").anger, 8);
        assert!(store.history.is_empty());

        backdate_decay_group(&mut store, 61_000);
        assert_eq!(store.apply_decay(DecayMode::Step).expect("冷却").anger, 7);
        assert_eq!(store.history.len(), 1);
        assert_eq!((store.history[0].from, store.history[0].to), (10, 7));
        assert_eq!(store.history[0].source, ChangeSource::Decay);

        // 结算后重新开一组，从当前值起算
        assert_eq!(store.apply_decay(DecayMode::Step).expect("冷却").anger, 6);
        assert_eq!(store.history.len(), 1);
        backdate_decay_group(&mut store, 61_000);
        store.apply_decay(DecayMode::Step).expect("冷却");
        assert_eq!(store.history.len(), 2);
        assert_eq!((store.history[0].from, store.history[0].to), (7, 5));
    }

    #[test]
    fn step_decay_flushes_group_when_reaching_zero() {
        let mut store = store_at(2);
        backdate_user_action(&mut store, 60_000);
        assert_eq!(store.apply_decay(DecayMode::Step).expect("冷却").anger, 1);
        assert!(store.history.is_empty());
        assert_eq!(store.apply_decay(DecayMode::Step).expect("冷却").anger, 0);
        assert_eq!(store.history.len(), 1);
        assert_eq!((store.history[0].from, store.history[0].to), (2, 0));
        assert!(store.decay_group.is_none());
        assert!(store.apply_decay(DecayMode::Step).is_none(), "归零后无变化");
    }

    #[test]
    fn user_action_flushes_pending_decay_group() {
        let mut store = store_at(10);
        backdate_user_action(&mut store, 60_000);
        store.apply_decay(DecayMode::Step).expect("冷却");
        assert!(store.history.is_empty());

        store.apply_change(50, ChangeSource::Click);
        assert_eq!(store.history.len(), 2);
        assert_eq!((store.history[0].from, store.history[0].to), (9, 50));
        assert_eq!(store.history[0].source, ChangeSource::Click);
        assert_eq!((store.history[1].from, store.history[1].to), (10, 9));
        assert_eq!(store.history[1].source, ChangeSource::Decay);
    }

    #[test]
    fn restore_seeds_restore_event() {
        let mut store = MoodStore::new();
        let at = iso_at(now_ms() - 1_000);
        let state = MoodState {
            anger: 55,
            version: 7,
            updated_at: at.clone(),
            last_user_action_at: at.clone(),
            history: vec![MoodEvent {
                at: at.clone(),
                from: 40,
                to: 55,
                source: ChangeSource::Hotkey,
                tier_changed: true,
            }],
            last_change_source: ChangeSource::Hotkey,
            last_user_change_version: 6,
        };

        store.restore(&state);
        let restored = store.state();
        assert_eq!(restored.anger, 55);
        assert_eq!(restored.version, 7);
        assert_eq!(restored.updated_at, at);
        assert_eq!(restored.last_change_source, ChangeSource::Hotkey);
        assert_eq!(restored.last_user_change_version, 6);
        assert_eq!(restored.history.len(), 2);
        assert_eq!(restored.history[0].source, ChangeSource::Restore);
        assert_eq!((restored.history[0].from, restored.history[0].to), (55, 55));
        assert!(!restored.history[0].tier_changed);
        assert_eq!(store.snapshot().tier, Tier::Angry);
        assert!(
            store.take_user_events().is_empty(),
            "restore 不进待推送队列"
        );
    }

    #[test]
    fn restore_skips_event_at_zero_anger() {
        let mut store = MoodStore::new();
        let state = MoodState {
            anger: 0,
            ..MoodState::default()
        };
        store.restore(&state);
        assert!(store.history.is_empty());
        assert_eq!(store.snapshot().tier, Tier::Calm);
    }

    #[test]
    fn restore_sorts_history_desc_and_caps_at_limit() {
        let mut store = MoodStore::new();
        let base = now_ms();
        let mut history: Vec<MoodEvent> = (0..130)
            .map(|index| MoodEvent {
                at: iso_at(base - index * 1_000),
                from: 0,
                to: (index % 100) as i32,
                source: ChangeSource::Wheel,
                tier_changed: false,
            })
            .collect();
        history.reverse();

        let state = MoodState {
            anger: 20,
            history,
            ..MoodState::default()
        };
        store.restore(&state);

        let restored = store.state().history;
        assert_eq!(restored.len(), MAX_HISTORY);
        assert_eq!(restored[0].source, ChangeSource::Restore);
        let stamps: Vec<i64> = restored
            .iter()
            .skip(1)
            .map(|event| parse_iso_ms(&event.at).expect("时间可解析"))
            .collect();
        assert!(
            stamps.windows(2).all(|pair| pair[0] >= pair[1]),
            "历史必须时间倒序"
        );
    }

    #[test]
    fn history_is_capped_at_hundred() {
        let mut store = store_at(0);
        for value in 1..=120 {
            store.apply_change(value % 101, ChangeSource::Click);
        }
        let state = store.state();
        assert_eq!(state.history.len(), MAX_HISTORY);
        assert_eq!(state.version, 120);
        assert!(state
            .history
            .windows(2)
            .all(|pair| parse_iso_ms(&pair[0].at) >= parse_iso_ms(&pair[1].at)));
    }

    #[test]
    fn zero_resets_and_records_zero_event() {
        let mut store = store_at(64);
        let snapshot = store.zero();
        assert_eq!(snapshot.anger, 0);
        assert_eq!(store.history.len(), 1);
        assert_eq!(store.history[0].source, ChangeSource::Zero);
        assert_eq!((store.history[0].from, store.history[0].to), (64, 0));
        assert_eq!(store.take_user_events().len(), 1);
    }

    #[test]
    fn snapshot_idle_seconds_floor_from_monotonic() {
        let mut store = store_at(0);
        backdate_user_action(&mut store, 2_500);
        assert_eq!(store.snapshot().idle_seconds, 2);

        store.mark_user_action();
        let idle = store.snapshot().idle_seconds;
        assert!(idle <= 1, "mark_user_action 后空闲归零（实际 {idle}）");
        assert_eq!(
            store.take_user_events().len(),
            0,
            "mark_user_action 不产生事件"
        );
    }
}
