//! Doomguy 像素脸：32×32 调色板索引网格渲染。
//!
//! 逐项移植自 Electron 版 `src/renderer/face/`：
//! - `face-renderer.ts`：底板（颈部/肩甲/头部轮廓/头盔/护耳/下颌带）+ 特征（眉/眼/瞳孔/鼻影/嘴/血/裂纹）
//! - `face-data.ts`：五档表情与档内动效参数
//! - `palettes.ts`：10 色调色板、档位强调色、辉光透明度
//!
//! # 时间基准（与 TS 完全一致，毫秒）
//! - 呼吸：`round(breathPx * sin(2π·t / periodMs))`，`t` 为毫秒；取整用 JS `Math.round` 语义
//!   （.5 向 +∞ 舍入，与 Rust `f64::round` 的“远离 0”不同，故统一走 [`js_round`]）。
//! - 抖动：`step = floor(t / (1000 / shakeHz))`，再用整数 hash（`hash(step)`、`hash(step + 977)`）
//!   生成 -1..1 伪随机，乘以 `shakePx * (0.5 + 0.5 * tierProgress)` 后取整。
//! - 眨眼：本模块只接收“本帧是否闭眼”，调度（`blinkMinMs..blinkMaxMs` 随机间隔 + `blinkMs` 持续）
//!   由调用方按 [`FaceParams`] 完成，和 TS 里 `scheduleBlink` 的分工相同。
//!
//! # 位移口径
//! TS 版把呼吸位移与抖动位移作用在 32×32 网格内部（底板 `blit` 与特征同时偏移同一个 `offset`），
//! 不是 canvas 层的 transform。因此这里也在 [`render`] 内部完成位移，返回的就是可直接整块放大绘制的
//! 最终 32×32 网格，`paint` 层无需再做位移。
//!
//! 仍留在 canvas 层、不属于本模块的效果：
//! - 受击闪红（`ctx.globalAlpha = 0.08` 全屏 `fillRect`）；
//! - 跨档 150ms 像素溶解（需要保留上一帧网格，属于有状态过渡）；
//! - 爆发缩放（`canvas.style.transform`）；
//! - reduced motion 与“受击 +2 血、放松递减血量”这类运行时状态。

use crate::model::Tier;

/// 网格边长
pub const SIZE: usize = 32;
/// 网格像素数（行优先，`y * SIZE + x`）
pub const GRID_LEN: usize = SIZE * SIZE;

// 调色板索引（对应 palettes.ts 的 TRANSPARENT..GLOW）
const TRANSPARENT: u8 = 0;
const OUTLINE: u8 = 1;
const SKIN: u8 = 2;
const SKIN_DARK: u8 = 3;
const HELMET: u8 = 4;
const HELMET_HI: u8 = 5;
const EYE_WHITE: u8 = 6;
const PUPIL: u8 = 7;
const BLOOD: u8 = 8;
const GLOW: u8 = 9;

/// 调色板：索引 → RGBA（R,G,B,A）。TS 侧是 ABGR 小端整数，这里换成人类可读的顺序。
const FACE_COLORS: [[u8; 4]; 10] = [
    [0x00, 0x00, 0x00, 0x00], // 0 透明 rgba(0,0,0,0)
    [0x0A, 0x0A, 0x0A, 0xFF], // 1 OUTLINE
    [0xC8, 0x9A, 0x6B, 0xFF], // 2 SKIN
    [0x8E, 0x62, 0x42, 0xFF], // 3 SKIN_DARK
    [0x4A, 0x4A, 0x4A, 0xFF], // 4 HELMET
    [0x6A, 0x6A, 0x6A, 0xFF], // 5 HELMET_HI
    [0xE8, 0xE2, 0xD0, 0xFF], // 6 EYE_WHITE
    [0x1A, 0x1A, 0x1A, 0xFF], // 7 PUPIL
    [0xA5, 0x12, 0x1A, 0xFF], // 8 BLOOD
    [0xFF, 0x6B, 0x1A, 0xFF], // 9 GLOW
];

/// 头部轮廓：每行 `(y, 左边界, 右边界)`，共 19 行
const HEAD_ROWS: [(i32, i32, i32); 19] = [
    (7, 11, 20),
    (8, 9, 22),
    (9, 8, 23),
    (10, 7, 24),
    (11, 6, 25),
    (12, 6, 25),
    (13, 6, 25),
    (14, 6, 25),
    (15, 6, 25),
    (16, 6, 25),
    (17, 6, 25),
    (18, 7, 24),
    (19, 7, 24),
    (20, 8, 23),
    (21, 8, 23),
    (22, 9, 22),
    (23, 9, 22),
    (24, 10, 21),
    (25, 11, 20),
];

/// 血迹位置，每个点向下画 2 像素
const BLOOD_SPOTS: [(i32, i32); 5] = [(7, 16), (8, 19), (23, 15), (22, 20), (6, 13)];

/// 嘴形
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MouthShape {
    Flat,
    Down,
    Grit,
    Open,
    Roar,
}

/// 瞳孔样式
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PupilStyle {
    Dark,
    Red,
    Glow,
}

/// 单档表情与动效参数（字段与 TS `FaceParams` 一一对应）
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct FaceParams {
    pub brow_drop: i32,
    pub eye_height: i32,
    pub pupil: PupilStyle,
    pub mouth: MouthShape,
    pub blood: u8,
    pub breath_px: i32,
    pub period_ms: u32,
    pub shake_px: f32,
    pub shake_hz: f32,
    pub blink: bool,
    pub blink_min_ms: u32,
    pub blink_max_ms: u32,
    pub blink_ms: u32,
    pub glow_alpha: f32,
}

const FACE_PARAMS: [FaceParams; 5] = [
    // CALM
    FaceParams {
        brow_drop: 0,
        eye_height: 3,
        pupil: PupilStyle::Dark,
        mouth: MouthShape::Flat,
        blood: 0,
        breath_px: 1,
        period_ms: 1600,
        shake_px: 0.0,
        shake_hz: 0.0,
        blink: true,
        blink_min_ms: 3000,
        blink_max_ms: 7000,
        blink_ms: 80,
        glow_alpha: 0.1,
    },
    // IRRITATED
    FaceParams {
        brow_drop: 1,
        eye_height: 1,
        pupil: PupilStyle::Dark,
        mouth: MouthShape::Down,
        blood: 0,
        breath_px: 1,
        period_ms: 1200,
        shake_px: 0.0,
        shake_hz: 0.0,
        blink: true,
        blink_min_ms: 3000,
        blink_max_ms: 7000,
        blink_ms: 80,
        glow_alpha: 0.14,
    },
    // ANGRY
    FaceParams {
        brow_drop: 2,
        eye_height: 2,
        pupil: PupilStyle::Red,
        mouth: MouthShape::Grit,
        blood: 1,
        breath_px: 1,
        period_ms: 1000,
        shake_px: 0.5,
        shake_hz: 6.0,
        blink: true,
        blink_min_ms: 4000,
        blink_max_ms: 8000,
        blink_ms: 60,
        glow_alpha: 0.2,
    },
    // FURIOUS
    FaceParams {
        brow_drop: 3,
        eye_height: 1,
        pupil: PupilStyle::Red,
        mouth: MouthShape::Open,
        blood: 3,
        breath_px: 2,
        period_ms: 800,
        shake_px: 1.5,
        shake_hz: 8.0,
        blink: true,
        blink_min_ms: 5000,
        blink_max_ms: 9000,
        blink_ms: 60,
        glow_alpha: 0.28,
    },
    // NUCLEAR
    FaceParams {
        brow_drop: 3,
        eye_height: 2,
        pupil: PupilStyle::Glow,
        mouth: MouthShape::Roar,
        blood: 5,
        breath_px: 2,
        period_ms: 600,
        shake_px: 3.0,
        shake_hz: 10.0,
        blink: false,
        blink_min_ms: 0,
        blink_max_ms: 0,
        blink_ms: 0,
        glow_alpha: 0.36,
    },
];

/// 档位强调色（TIER_ACCENT）
const TIER_ACCENT: [[u8; 4]; 5] = [
    [0x6E, 0x8B, 0x5B, 0xFF], // CALM
    [0xD9, 0xA4, 0x41, 0xFF], // IRRITATED
    [0xFF, 0x6B, 0x1A, 0xFF], // ANGRY
    [0xE0, 0x3A, 0x2F, 0xFF], // FURIOUS
    [0xFF, 0x3B, 0x1F, 0xFF], // NUCLEAR
];

fn tier_index(tier: Tier) -> usize {
    match tier {
        Tier::Calm => 0,
        Tier::Irritated => 1,
        Tier::Angry => 2,
        Tier::Furious => 3,
        Tier::Nuclear => 4,
    }
}

/// 档位表情参数
pub fn params(tier: Tier) -> FaceParams {
    FACE_PARAMS[tier_index(tier)]
}

/// `FACE_COLORS[index]` 的 RGBA；越界返回全透明
pub fn palette(index: u8) -> [u8; 4] {
    match FACE_COLORS.get(index as usize) {
        Some(color) => *color,
        None => [0, 0, 0, 0],
    }
}

/// 档位强调色（TIER_ACCENT）
pub fn accent(tier: Tier) -> [u8; 4] {
    TIER_ACCENT[tier_index(tier)]
}

/// 档位辉光透明度
pub fn glow_alpha(tier: Tier) -> f32 {
    params(tier).glow_alpha
}

fn set_pixel(grid: &mut [u8; GRID_LEN], x: i32, y: i32, color: u8) {
    if x < 0 || y < 0 || x >= SIZE as i32 || y >= SIZE as i32 {
        return;
    }
    grid[y as usize * SIZE + x as usize] = color;
}

fn fill_rect(grid: &mut [u8; GRID_LEN], x0: i32, y0: i32, x1: i32, y1: i32, color: u8) {
    for y in y0..=y1 {
        for x in x0..=x1 {
            set_pixel(grid, x, y, color);
        }
    }
}

/// 把 `src` 的非透明像素按位移拷到 `dst`
fn blit(src: &[u8; GRID_LEN], dst: &mut [u8; GRID_LEN], dx: i32, dy: i32) {
    for y in 0..SIZE as i32 {
        let target_y = y + dy;
        if target_y < 0 || target_y >= SIZE as i32 {
            continue;
        }
        for x in 0..SIZE as i32 {
            let color = src[y as usize * SIZE + x as usize];
            if color == TRANSPARENT {
                continue;
            }
            let target_x = x + dx;
            if target_x < 0 || target_x >= SIZE as i32 {
                continue;
            }
            dst[target_y as usize * SIZE + target_x as usize] = color;
        }
    }
}

/// 底板：颈与肩甲 → 头部轮廓 → 头盔穹顶/亮边/脊线 → 护耳 → 下颌带 →（NUCLEAR）额头裂纹
fn build_base(tier: Tier) -> [u8; GRID_LEN] {
    let mut grid = [TRANSPARENT; GRID_LEN];

    // 颈与肩甲
    fill_rect(&mut grid, 13, 26, 18, 27, SKIN_DARK);
    fill_rect(&mut grid, 2, 28, 29, 28, HELMET_HI);
    fill_rect(&mut grid, 2, 29, 29, 31, HELMET);
    fill_rect(&mut grid, 2, 28, 2, 31, OUTLINE);
    fill_rect(&mut grid, 29, 28, 29, 31, OUTLINE);

    // 头部轮廓
    for (y, x0, x1) in HEAD_ROWS {
        fill_rect(&mut grid, x0, y, x1, y, SKIN);
        set_pixel(&mut grid, x0, y, OUTLINE);
        set_pixel(&mut grid, x1, y, OUTLINE);
        set_pixel(&mut grid, x1 - 1, y, SKIN_DARK);
        set_pixel(&mut grid, x1 - 2, y, SKIN_DARK);
    }
    fill_rect(&mut grid, 12, 25, 19, 25, OUTLINE);

    // 头盔穹顶
    fill_rect(&mut grid, 13, 2, 18, 2, HELMET);
    fill_rect(&mut grid, 10, 3, 21, 3, HELMET);
    fill_rect(&mut grid, 8, 4, 23, 4, HELMET);
    fill_rect(&mut grid, 7, 5, 24, 5, HELMET);
    fill_rect(&mut grid, 6, 6, 25, 6, HELMET);
    fill_rect(&mut grid, 5, 7, 26, 7, HELMET);
    // 顶部亮边与中央脊线
    fill_rect(&mut grid, 13, 2, 18, 2, HELMET_HI);
    fill_rect(&mut grid, 10, 3, 12, 3, HELMET_HI);
    fill_rect(&mut grid, 8, 4, 9, 4, HELMET_HI);
    fill_rect(&mut grid, 15, 2, 16, 5, HELMET_HI);
    // 两侧护耳
    fill_rect(&mut grid, 4, 8, 5, 13, HELMET);
    fill_rect(&mut grid, 26, 8, 27, 13, HELMET);
    fill_rect(&mut grid, 4, 8, 4, 13, OUTLINE);
    fill_rect(&mut grid, 27, 8, 27, 13, OUTLINE);
    // 下颌带
    fill_rect(&mut grid, 5, 14, 5, 19, OUTLINE);
    fill_rect(&mut grid, 26, 14, 26, 19, OUTLINE);

    if tier == Tier::Nuclear {
        // 额头裂纹
        set_pixel(&mut grid, 9, 9, OUTLINE);
        set_pixel(&mut grid, 10, 10, OUTLINE);
        set_pixel(&mut grid, 11, 10, OUTLINE);
        set_pixel(&mut grid, 22, 9, OUTLINE);
        set_pixel(&mut grid, 21, 10, OUTLINE);
    }

    grid
}

fn draw_eye(
    grid: &mut [u8; GRID_LEN],
    origin_x: i32,
    params: &FaceParams,
    offset_x: i32,
    offset_y: i32,
    eye_closed: bool,
) {
    let height = params.eye_height;
    let base_y = 14;

    if eye_closed {
        // 闭眼：整只眼压成一条瞳孔线
        fill_rect(
            grid,
            origin_x + offset_x,
            base_y + offset_y,
            origin_x + 4 + offset_x,
            base_y + offset_y,
            PUPIL,
        );
        return;
    }

    if params.pupil == PupilStyle::Glow {
        // 核爆档：整只眼发光
        fill_rect(
            grid,
            origin_x + offset_x,
            base_y + offset_y,
            origin_x + 4 + offset_x,
            base_y + (height - 1).max(0) + offset_y,
            GLOW,
        );
        return;
    }

    if height <= 1 {
        // 压成一条缝：只见瞳孔
        let color = if params.pupil == PupilStyle::Red {
            BLOOD
        } else {
            PUPIL
        };
        fill_rect(
            grid,
            origin_x + 1 + offset_x,
            base_y + offset_y,
            origin_x + 3 + offset_x,
            base_y + offset_y,
            color,
        );
        return;
    }

    fill_rect(
        grid,
        origin_x + offset_x,
        base_y + offset_y,
        origin_x + 4 + offset_x,
        base_y + height - 1 + offset_y,
        EYE_WHITE,
    );

    let pupil_color = if params.pupil == PupilStyle::Red {
        BLOOD
    } else {
        PUPIL
    };
    let pupil_y = base_y + (height - 1) / 2 + offset_y;
    fill_rect(
        grid,
        origin_x + 1 + offset_x,
        pupil_y,
        origin_x + 2 + offset_x,
        pupil_y,
        pupil_color,
    );
}

/// 眉毛：从外侧往内侧画 4 段，每段 2 像素高，按 `browDrop` 逐段下压
fn draw_brow(
    grid: &mut [u8; GRID_LEN],
    outer_x: i32,
    inner_x: i32,
    params: &FaceParams,
    offset_x: i32,
    offset_y: i32,
    broken: bool,
) {
    let step = (inner_x - outer_x).signum();
    for i in 0..4 {
        if broken && i == 2 {
            continue;
        }
        let x = outer_x + step * i;
        let y = 11 + js_round((params.brow_drop * i) as f64 / 3.0) + offset_y;
        set_pixel(grid, x + offset_x, y, OUTLINE);
        set_pixel(grid, x + offset_x, y + 1, OUTLINE);
    }
}

fn draw_mouth(grid: &mut [u8; GRID_LEN], params: &FaceParams, offset_x: i32, offset_y: i32) {
    let (ox, oy) = (offset_x, offset_y);

    match params.mouth {
        MouthShape::Flat => {
            fill_rect(grid, 12 + ox, 22 + oy, 19 + ox, 22 + oy, OUTLINE);
        }
        MouthShape::Down => {
            fill_rect(grid, 13 + ox, 22 + oy, 18 + ox, 22 + oy, OUTLINE);
            set_pixel(grid, 12 + ox, 23 + oy, OUTLINE);
            set_pixel(grid, 19 + ox, 23 + oy, OUTLINE);
        }
        MouthShape::Grit => {
            fill_rect(grid, 11 + ox, 21 + oy, 20 + ox, 22 + oy, OUTLINE);
            for x in [12, 14, 16, 18] {
                set_pixel(grid, x + ox, 21 + oy, EYE_WHITE);
            }
            for x in [13, 15, 17, 19] {
                set_pixel(grid, x + ox, 22 + oy, EYE_WHITE);
            }
        }
        MouthShape::Open => {
            fill_rect(grid, 11 + ox, 20 + oy, 20 + ox, 23 + oy, OUTLINE);
            for x in [12, 14, 16, 18] {
                set_pixel(grid, x + ox, 20 + oy, EYE_WHITE);
            }
            for x in [13, 15, 17, 19] {
                set_pixel(grid, x + ox, 22 + oy, EYE_WHITE);
            }
        }
        MouthShape::Roar => {
            fill_rect(grid, 10 + ox, 19 + oy, 21 + ox, 23 + oy, OUTLINE);
            for x in [11, 13, 15, 17, 19] {
                set_pixel(grid, x + ox, 19 + oy, EYE_WHITE);
            }
            for x in [12, 14, 16, 18, 20] {
                set_pixel(grid, x + ox, 23 + oy, EYE_WHITE);
            }
        }
    }
}

/// 特征绘制顺序：左眉 → 右眉 → 左眼 → 右眼 → 鼻影 → 嘴 → 血迹
fn draw_features(
    grid: &mut [u8; GRID_LEN],
    params: &FaceParams,
    offset_x: i32,
    offset_y: i32,
    eye_closed: bool,
    blood_count: usize,
) {
    draw_brow(grid, 8, 14, params, offset_x, offset_y, false);
    draw_brow(
        grid,
        23,
        17,
        params,
        offset_x,
        offset_y,
        params.pupil == PupilStyle::Glow,
    );

    draw_eye(grid, 9, params, offset_x, offset_y, eye_closed);
    draw_eye(grid, 18, params, offset_x, offset_y, eye_closed);

    // 鼻影
    set_pixel(grid, 15 + offset_x, 17 + offset_y, SKIN_DARK);
    set_pixel(grid, 16 + offset_x, 17 + offset_y, SKIN_DARK);
    set_pixel(grid, 15 + offset_x, 18 + offset_y, SKIN_DARK);

    draw_mouth(grid, params, offset_x, offset_y);

    for &(x, y) in BLOOD_SPOTS.iter().take(blood_count) {
        set_pixel(grid, x + offset_x, y + offset_y, BLOOD);
        set_pixel(grid, x + offset_x, y + 1 + offset_y, BLOOD);
    }
}

/// JS `Math.round`：.5 一律向 +∞ 舍入
fn js_round(value: f64) -> i32 {
    (value + 0.5).floor() as i32
}

/// 整数 hash → [0, 1)，复刻 TS 版（`Math.imul` 为 int32 环绕乘法）
fn hash(value: u32) -> f64 {
    let mut x = (value ^ 0x9e37_79b9).wrapping_mul(0x85eb_ca6b);
    x ^= x >> 13;
    x = x.wrapping_mul(0xc2b2_ae35);
    let mixed = x ^ (x >> 16);
    mixed as f64 / 4_294_967_296.0
}

/// 呼吸位移（像素）：`round(breathPx * sin(2π·t / periodMs))`
fn breath_offset(params: &FaceParams, time_ms: u64) -> i32 {
    let phase = 2.0 * std::f64::consts::PI * time_ms as f64 / params.period_ms as f64;
    js_round(params.breath_px as f64 * phase.sin())
}

/// 抖动位移（像素）：按 `shakeHz` 切时间片取伪随机，幅度随档内进度放大
fn shake_offset(params: &FaceParams, time_ms: u64, tier_progress: f32) -> (i32, i32) {
    let amplitude = params.shake_px as f64 * (0.5 + 0.5 * tier_progress as f64);
    if amplitude <= 0.0 || params.shake_hz <= 0.0 {
        return (0, 0);
    }
    let step = (time_ms as f64 / (1000.0 / params.shake_hz as f64)).floor() as u32;
    let shake_x = js_round((hash(step) * 2.0 - 1.0) * amplitude);
    let shake_y = js_round((hash(step.wrapping_add(977)) * 2.0 - 1.0) * amplitude);
    (shake_x, shake_y)
}

/// 呼吸与抖动的整数位移。画面只由这三个值决定动画部分，
/// 调用方可用它做“场景是否变化”的判断，避免无效重绘。
pub fn motion_offsets(tier: Tier, time_ms: u64, tier_progress: f32) -> (i32, i32, i32) {
    motion_offsets_with(tier, time_ms, tier_progress, Motion::Full)
}

/// 动效开关：系统开启「减少动态效果」时只关抖动，呼吸与表情照常。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Motion {
    Full,
    NoShake,
}

/// 同 [`motion_offsets`]，可按 `Motion` 关掉抖动。
pub fn motion_offsets_with(
    tier: Tier,
    time_ms: u64,
    tier_progress: f32,
    motion: Motion,
) -> (i32, i32, i32) {
    let params = params(tier);
    let breath = breath_offset(&params, time_ms);
    let (shake_x, shake_y) = match motion {
        Motion::Full => shake_offset(&params, time_ms, tier_progress),
        Motion::NoShake => (0, 0),
    };
    (breath, shake_x, shake_y)
}

/// 渲染一帧 32×32 调色板索引网格（行优先，0 = 透明）。
///
/// `time_ms` 是单调毫秒时钟（对应 TS 里传给 `render` 的 rAF 时间戳）；
/// `blink` 表示“本帧闭眼”，由调用方按 `blinkMinMs/blinkMaxMs/blinkMs` 调度后传入；
/// 档位 `blink == false`（核爆）时该入参被忽略，与 TS 的调度口径一致。
///
/// 档内进度按 1 处理（抖动取该档最大幅度）。需要和 TS 的 `tierProgress`
/// 联动（例如 `paint` 层按怒气值算档内位置）时用 [`render_with_progress`]。
pub fn render(tier: Tier, time_ms: u64, blink: bool) -> [u8; GRID_LEN] {
    render_with_progress(tier, time_ms, blink, 1.0)
}

/// 同 [`render`]，额外接收档内进度 `tier_progress`（0..1，对应 TS 的 `tierProgress`）。
pub fn render_with_progress(
    tier: Tier,
    time_ms: u64,
    blink: bool,
    tier_progress: f32,
) -> [u8; GRID_LEN] {
    render_with_motion(tier, time_ms, blink, tier_progress, Motion::Full)
}

/// 同 [`render_with_progress`]，额外按 `Motion` 决定是否抖动。
pub fn render_with_motion(
    tier: Tier,
    time_ms: u64,
    blink: bool,
    tier_progress: f32,
    motion: Motion,
) -> [u8; GRID_LEN] {
    let params = params(tier);
    let (breath, shake_x, shake_y) = motion_offsets_with(tier, time_ms, tier_progress, motion);
    let offset_y = shake_y + breath;

    let mut grid = [TRANSPARENT; GRID_LEN];
    let base = build_base(tier);
    blit(&base, &mut grid, shake_x, offset_y);

    let blood_count = (params.blood as usize).min(BLOOD_SPOTS.len());
    // TS 的 scheduleBlink 在 params.blink 为 false 时把 nextBlinkAt 置成 +∞，
    // blinkUntil 永不更新，整帧也就不会闭眼。这里沿用同一口径：
    // 入参 blink 只在档位允许眨眼时生效（核爆档始终睁眼）。
    draw_features(
        &mut grid,
        &params,
        shake_x,
        offset_y,
        blink && params.blink,
        blood_count,
    );

    grid
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL_TIERS: [Tier; 5] = [
        Tier::Calm,
        Tier::Irritated,
        Tier::Angry,
        Tier::Furious,
        Tier::Nuclear,
    ];

    fn opaque_count(grid: &[u8; GRID_LEN]) -> usize {
        grid.iter().filter(|&&value| value != TRANSPARENT).count()
    }

    #[test]
    fn palette_matches_ts_table() {
        assert_eq!(FACE_COLORS.len(), 10);
        assert_eq!(palette(0), [0, 0, 0, 0]);
        assert_eq!(palette(1), [10, 10, 10, 255]);
        assert_eq!(palette(2), [200, 154, 107, 255]);
        assert_eq!(palette(3), [142, 98, 66, 255]);
        assert_eq!(palette(4), [74, 74, 74, 255]);
        assert_eq!(palette(5), [106, 106, 106, 255]);
        assert_eq!(palette(6), [232, 226, 208, 255]);
        assert_eq!(palette(7), [26, 26, 26, 255]);
        assert_eq!(palette(8), [165, 18, 26, 255]);
        assert_eq!(palette(9), [255, 107, 26, 255]);
        // 越界不 panic
        assert_eq!(palette(200), [0, 0, 0, 0]);
    }

    #[test]
    fn accent_and_glow_match_ts_table() {
        assert_eq!(accent(Tier::Calm), [0x6E, 0x8B, 0x5B, 255]);
        assert_eq!(accent(Tier::Irritated), [0xD9, 0xA4, 0x41, 255]);
        assert_eq!(accent(Tier::Angry), [0xFF, 0x6B, 0x1A, 255]);
        assert_eq!(accent(Tier::Furious), [0xE0, 0x3A, 0x2F, 255]);
        assert_eq!(accent(Tier::Nuclear), [0xFF, 0x3B, 0x1F, 255]);
        assert_eq!(glow_alpha(Tier::Calm), 0.1);
        assert_eq!(glow_alpha(Tier::Irritated), 0.14);
        assert_eq!(glow_alpha(Tier::Angry), 0.2);
        assert_eq!(glow_alpha(Tier::Furious), 0.28);
        assert_eq!(glow_alpha(Tier::Nuclear), 0.36);
    }

    #[test]
    fn params_match_ts_table() {
        let calm = params(Tier::Calm);
        assert_eq!(calm.eye_height, 3);
        assert_eq!(calm.mouth, MouthShape::Flat);
        assert_eq!(calm.period_ms, 1600);
        assert_eq!(calm.breath_px, 1);
        assert!(calm.blink);
        assert_eq!(calm.blink_ms, 80);

        let angry = params(Tier::Angry);
        assert_eq!(angry.brow_drop, 2);
        assert_eq!(angry.pupil, PupilStyle::Red);
        assert_eq!(angry.mouth, MouthShape::Grit);
        assert_eq!(angry.blood, 1);
        assert_eq!(angry.shake_px, 0.5);
        assert_eq!(angry.shake_hz, 6.0);
        assert_eq!(angry.blink_min_ms, 4000);
        assert_eq!(angry.blink_max_ms, 8000);

        let nuclear = params(Tier::Nuclear);
        assert_eq!(nuclear.pupil, PupilStyle::Glow);
        assert_eq!(nuclear.mouth, MouthShape::Roar);
        assert_eq!(nuclear.blood, 5);
        assert_eq!(nuclear.shake_px, 3.0);
        assert_eq!(nuclear.shake_hz, 10.0);
        assert!(!nuclear.blink);
        assert_eq!(nuclear.period_ms, 600);
    }

    #[test]
    fn grid_shape_and_indices_are_valid() {
        assert_eq!(GRID_LEN, 1024);
        let times = [0u64, 1, 37, 100, 333, 800, 1234, 2500, 9999];
        for tier in ALL_TIERS {
            for time in times {
                for blink in [false, true] {
                    let grid = render(tier, time, blink);
                    assert_eq!(grid.len(), GRID_LEN);
                    assert!(
                        grid.iter().all(|&index| index <= GLOW),
                        "{tier:?} t={time} 出现越界调色板索引"
                    );
                    assert!(
                        opaque_count(&grid) > 200,
                        "{tier:?} t={time} blink={blink} 几乎全透明"
                    );
                }
            }
        }
    }

    #[test]
    fn render_is_deterministic() {
        for tier in ALL_TIERS {
            for time in [0u64, 617, 2048] {
                for blink in [false, true] {
                    assert_eq!(
                        render(tier, time, blink),
                        render(tier, time, blink),
                        "{tier:?} t={time} 渲染结果应可复现"
                    );
                }
            }
        }
    }

    /// 该帧底板与特征的整体位移 `(dx, dy)`：抖动 + 呼吸
    fn frame_offset(tier: Tier, time_ms: u64, tier_progress: f32) -> (i32, i32) {
        let params = params(tier);
        let (shake_x, shake_y) = shake_offset(&params, time_ms, tier_progress);
        (shake_x, shake_y + breath_offset(&params, time_ms))
    }

    fn pixel(grid: &[u8; GRID_LEN], x: i32, y: i32) -> u8 {
        grid[y as usize * SIZE + x as usize]
    }

    #[test]
    fn tiers_produce_different_faces() {
        for time in [0u64, 500, 1200] {
            assert_ne!(
                render(Tier::Calm, time, false),
                render(Tier::Nuclear, time, false),
                "CALM 与 NUCLEAR 在 t={time} 应明显不同"
            );
            assert_ne!(
                render(Tier::Calm, time, false),
                render(Tier::Furious, time, false)
            );
            assert_ne!(
                render(Tier::Irritated, time, false),
                render(Tier::Angry, time, false)
            );
        }

        // 核爆档眼睛是整块辉光，平静档是眼白 + 瞳孔；核爆档还多出额头裂纹
        let calm = render(Tier::Calm, 0, false);
        let nuclear = render(Tier::Nuclear, 0, false);
        let (calm_dx, calm_dy) = frame_offset(Tier::Calm, 0, 1.0);
        let (nuclear_dx, nuclear_dy) = frame_offset(Tier::Nuclear, 0, 1.0);
        assert_eq!((calm_dx, calm_dy), (0, 0), "平静档无抖动、呼吸在 t=0 为 0");

        assert_eq!(pixel(&calm, 9 + calm_dx, 14 + calm_dy), EYE_WHITE);
        assert_eq!(pixel(&calm, 10 + calm_dx, 15 + calm_dy), PUPIL);
        assert_eq!(pixel(&nuclear, 9 + nuclear_dx, 14 + nuclear_dy), GLOW);
        assert_eq!(pixel(&nuclear, 12 + nuclear_dx, 15 + nuclear_dy), GLOW);

        assert_eq!(pixel(&calm, 9 + calm_dx, 9 + calm_dy), SKIN);
        assert_eq!(pixel(&nuclear, 9 + nuclear_dx, 9 + nuclear_dy), OUTLINE);
        assert_eq!(pixel(&calm, 10 + calm_dx, 10 + calm_dy), SKIN);
        assert_eq!(pixel(&nuclear, 10 + nuclear_dx, 10 + nuclear_dy), OUTLINE);
    }

    #[test]
    fn blink_changes_eye_region() {
        // t=0 时呼吸为 0；档内进度取 0 把抖动压到最小，位移只影响定位基准，不影响结论
        for tier in [Tier::Calm, Tier::Irritated, Tier::Angry, Tier::Furious] {
            let open = render_with_progress(tier, 0, false, 0.0);
            let closed = render_with_progress(tier, 0, true, 0.0);
            let (dx, dy) = frame_offset(tier, 0, 0.0);
            assert_ne!(open, closed, "{tier:?} 眨眼应改变画面");

            // 闭眼后眼睛区域只剩一条瞳孔线（y = 14 + dy，x 覆盖 origin..origin + 4）
            for origin_x in [9, 18] {
                for step in [0, 4] {
                    assert_eq!(
                        pixel(&closed, origin_x + step + dx, 14 + dy),
                        PUPIL,
                        "{tier:?} 眼部 ({origin_x}+{step}) 闭眼"
                    );
                }
            }

            // 差异只允许出现在眼部矩形内：行 14..=16（最高眼高 3），列取左右眼各自的范围
            for y in 0..SIZE as i32 {
                for x in 0..SIZE as i32 {
                    if pixel(&open, x, y) == pixel(&closed, x, y) {
                        continue;
                    }
                    let in_eye_rows = (14 + dy..=16 + dy).contains(&y);
                    let in_left_eye = (9 + dx..=13 + dx).contains(&x);
                    let in_right_eye = (18 + dx..=22 + dx).contains(&x);
                    assert!(
                        in_eye_rows && (in_left_eye || in_right_eye),
                        "{tier:?} 眨眼改动了眼部以外像素 ({x},{y})"
                    );
                }
            }
        }
    }

    #[test]
    fn nuclear_ignores_blink() {
        // NUCLEAR 的 params.blink 为 false：TS 侧 scheduleBlink 不进闭眼，这里同样忽略入参
        assert!(!params(Tier::Nuclear).blink);
        for time in [0u64, 600, 1001, 2500] {
            assert_eq!(
                render(Tier::Nuclear, time, true),
                render(Tier::Nuclear, time, false),
                "核爆档 t={time} 不应因 blink 改变画面"
            );
        }
    }

    #[test]
    fn breath_uses_millisecond_phase() {
        // CALM: breathPx=1, period=1600ms → 400ms 处 sin=1 → 呼吸 +1 像素
        let base = render(Tier::Calm, 0, false);
        let shifted = render(Tier::Calm, 400, false);
        assert_eq!(breath_offset(&params(Tier::Calm), 0), 0);
        assert_eq!(breath_offset(&params(Tier::Calm), 400), 1);
        assert_eq!(breath_offset(&params(Tier::Calm), 800), 0);
        assert_eq!(breath_offset(&params(Tier::Calm), 1200), -1);
        // 位移就是把整块网格下移 1 像素：第 0 行变空，第 y 行等于原来的 y-1 行
        assert!(base[0..SIZE].iter().all(|&value| value == TRANSPARENT));
        for y in 1..SIZE {
            for x in 0..SIZE {
                assert_eq!(
                    shifted[y * SIZE + x],
                    base[(y - 1) * SIZE + x],
                    "呼吸位移后 ({x},{y}) 应对应原 ({x},{})",
                    y - 1
                );
            }
        }
    }

    #[test]
    fn js_round_matches_javascript() {
        assert_eq!(js_round(0.5), 1);
        assert_eq!(js_round(-0.5), 0);
        assert_eq!(js_round(1.5), 2);
        assert_eq!(js_round(-1.5), -1);
        assert_eq!(js_round(2.4999), 2);
    }

    #[test]
    fn hash_matches_ts_sequence() {
        // 用 node 直接跑 face-renderer.ts 里的 hash() 得到的值
        assert!(
            (hash(0) - 0.114_787_745_057).abs() < 1e-12,
            "hash(0)={}",
            hash(0)
        );
        assert!(
            (hash(1) - 0.246_789_968_805).abs() < 1e-12,
            "hash(1)={}",
            hash(1)
        );
        assert!(
            (hash(10) - 0.450_282_827_020).abs() < 1e-12,
            "hash(10)={}",
            hash(10)
        );
        assert!(
            (hash(11) - 0.729_314_737_022).abs() < 1e-12,
            "hash(11)={}",
            hash(11)
        );
        assert!(
            (hash(977) - 0.802_658_507_135).abs() < 1e-12,
            "hash(977)={}",
            hash(977)
        );
    }

    #[test]
    fn matches_ts_renderer_goldens() {
        for &(name, tier, time, blink, progress, golden) in TS_GOLDENS {
            let grid = render_with_progress(tier, time, blink, progress);
            let expected = decode_golden(golden);
            for y in 0..SIZE {
                let actual_row = &grid[y * SIZE..(y + 1) * SIZE];
                let expected_row = &expected[y * SIZE..(y + 1) * SIZE];
                assert_eq!(
                    actual_row, expected_row,
                    "{name} 第 {y} 行与 TS 输出不一致\nTS : {:?}\nRust: {:?}",
                    expected_row, actual_row
                );
            }
        }
    }

    fn decode_golden(text: &str) -> [u8; GRID_LEN] {
        let digits: Vec<u8> = text
            .bytes()
            .filter(|byte| byte.is_ascii_digit())
            .map(|byte| byte - b'0')
            .collect();
        assert_eq!(digits.len(), GRID_LEN, "基准数据长度应为 1024");
        let mut grid = [TRANSPARENT; GRID_LEN];
        grid.copy_from_slice(&digits);
        grid
    }

    /// TS 版 `FaceRenderer.render` 在相同 (tier, time, blink, tierProgress) 下的 32×32 索引输出。
    /// 采集方式：用 esbuild 打包 `src/renderer/face/*.ts`，喂一个只保留 `putImageData` 的假 canvas，
    /// 读回 ImageData 字节后按 ABGR 反查调色板索引，逐像素落到下面的字符网格。
    const TS_GOLDENS: &[(&str, Tier, u64, bool, f32, &str)] = &[
        (
            "calm_t0",
            Tier::Calm,
            0,
            false,
            1.0,
            "\
            00000000000000000000000000000000
            00000000000000000000000000000000
            00000000000005555550000000000000
            00000000005554455444440000000000
            00000000554444455444444400000000
            00000004444444455444444440000000
            00000044444444444444444444000000
            00000444444444444444444444400000
            00001400012222222222331000410000
            00001400122222222222233100410000
            00001401222222222222223310410000
            00001412111122222222111131410000
            00001412111122222222111131410000
            00001412222222222222222331410000
            00000112266666222266666331100000
            00000112267766222267766331100000
            00000112266666222266666331100000
            00000112222222233222222331100000
            00000101222222232222223310100000
            00000101222222222222223310100000
            00000000122222222222233100000000
            00000000122222222222233100000000
            00000000012211111111331000000000
            00000000012222222222331000000000
            00000000001222222223310000000000
            00000000000111111111100000000000
            00000000000003333330000000000000
            00000000000003333330000000000000
            00155555555555555555555555555100
            00144444444444444444444444444100
            00144444444444444444444444444100
            00144444444444444444444444444100
            ",
        ),
        (
            "calm_t1234_blink",
            Tier::Calm,
            1234,
            true,
            1.0,
            "\
            00000000000000000000000000000000
            00000000000005555550000000000000
            00000000005554455444440000000000
            00000000554444455444444400000000
            00000004444444455444444440000000
            00000044444444444444444444000000
            00000444444444444444444444400000
            00001400012222222222331000410000
            00001400122222222222233100410000
            00001401222222222222223310410000
            00001412111122222222111131410000
            00001412111122222222111131410000
            00001412222222222222222331410000
            00000112277777222277777331100000
            00000112222222222222222331100000
            00000112222222222222222331100000
            00000112222222233222222331100000
            00000101222222232222223310100000
            00000101222222222222223310100000
            00000000122222222222233100000000
            00000000122222222222233100000000
            00000000012211111111331000000000
            00000000012222222222331000000000
            00000000001222222223310000000000
            00000000000111111111100000000000
            00000000000003333330000000000000
            00000000000003333330000000000000
            00155555555555555555555555555100
            00144444444444444444444444444100
            00144444444444444444444444444100
            00144444444444444444444444444100
            00000000000000000000000000000000
            ",
        ),
        (
            "irritated_t1000",
            Tier::Irritated,
            1000,
            false,
            1.0,
            "\
            00000000000000000000000000000000
            00000000000005555550000000000000
            00000000005554455444440000000000
            00000000554444455444444400000000
            00000004444444455444444440000000
            00000044444444444444444444000000
            00000444444444444444444444400000
            00001400012222222222331000410000
            00001400122222222222233100410000
            00001401222222222222223310410000
            00001412112222222222221131410000
            00001412111122222222111131410000
            00001412221122222222112331410000
            00000112227772222227772331100000
            00000112222222222222222331100000
            00000112222222222222222331100000
            00000112222222233222222331100000
            00000101222222232222223310100000
            00000101222222222222223310100000
            00000000122222222222233100000000
            00000000122222222222233100000000
            00000000012221111112331000000000
            00000000012212222221331000000000
            00000000001222222223310000000000
            00000000000111111111100000000000
            00000000000003333330000000000000
            00000000000003333330000000000000
            00155555555555555555555555555100
            00144444444444444444444444444100
            00144444444444444444444444444100
            00144444444444444444444444444100
            00000000000000000000000000000000
            ",
        ),
        (
            "angry_t333",
            Tier::Angry,
            333,
            false,
            1.0,
            "\
            00000000000000000000000000000000
            00000000000000000000000000000000
            00000000000000000000000000000000
            00000000000005555550000000000000
            00000000005554455444440000000000
            00000000554444455444444400000000
            00000004444444455444444440000000
            00000044444444444444444444000000
            00000444444444444444444444400000
            00001400012222222222331000410000
            00001400122222222222233100410000
            00001401222222222222223310410000
            00001412122222222222222131410000
            00001412111222222222211131410000
            00001412211122222222111331410000
            00000112268866222268866331100000
            00000112266666222266666331100000
            00000118222222222222222331100000
            00000118222222233222222331100000
            00000101222222232222223310100000
            00000101222222222222223310100000
            00000000122222222222233100000000
            00000000122161616161133100000000
            00000000012116161616131000000000
            00000000012222222222331000000000
            00000000001222222223310000000000
            00000000000111111111100000000000
            00000000000003333330000000000000
            00000000000003333330000000000000
            00155555555555555555555555555100
            00144444444444444444444444444100
            00144444444444444444444444444100
            ",
        ),
        (
            "angry_t500_blink",
            Tier::Angry,
            500,
            true,
            1.0,
            "\
            00000000000000000000000000000000
            00000000000000000000000000000000
            00000000000005555550000000000000
            00000000005554455444440000000000
            00000000554444455444444400000000
            00000004444444455444444440000000
            00000044444444444444444444000000
            00000444444444444444444444400000
            00001400012222222222331000410000
            00001400122222222222233100410000
            00001401222222222222223310410000
            00001412122222222222222131410000
            00001412111222222222211131410000
            00001412211122222222111331410000
            00000112277777222277777331100000
            00000112222222222222222331100000
            00000118222222222222222331100000
            00000118222222233222222331100000
            00000101222222232222223310100000
            00000101222222222222223310100000
            00000000122222222222233100000000
            00000000122161616161133100000000
            00000000012116161616131000000000
            00000000012222222222331000000000
            00000000001222222223310000000000
            00000000000111111111100000000000
            00000000000003333330000000000000
            00000000000003333330000000000000
            00155555555555555555555555555100
            00144444444444444444444444444100
            00144444444444444444444444444100
            00144444444444444444444444444100
            ",
        ),
        (
            "furious_t777_progress0",
            Tier::Furious,
            777,
            false,
            0.0,
            "\
            00000000000000000000000000000000
            00000000000000000000000000000000
            00000000000005555550000000000000
            00000000005554455444440000000000
            00000000554444455444444400000000
            00000004444444455444444440000000
            00000044444444444444444444000000
            00000444444444444444444444400000
            00001400012222222222331000410000
            00001400122222222222233100410000
            00001401222222222222223310410000
            00001412122222222222222131410000
            00001412112222222222221131410000
            00001412211222222222211331410000
            00000112228882222228882331100000
            00000112222122222222122831100000
            00000118222222222222222831100000
            00000118222222233222222331100000
            00000101222222232222223310100000
            00000101822222222222223310100000
            00000000822161616161133100000000
            00000000122111111111133100000000
            00000000012116161616131000000000
            00000000012111111111131000000000
            00000000001222222223310000000000
            00000000000111111111100000000000
            00000000000003333330000000000000
            00000000000003333330000000000000
            00155555555555555555555555555100
            00144444444444444444444444444100
            00144444444444444444444444444100
            00144444444444444444444444444100
            ",
        ),
        (
            "furious_t125_shake_x",
            Tier::Furious,
            125,
            false,
            1.0,
            "\
            00000000000000000000000000000000
            00000000000000000000000000000000
            00000000000000000000000000000000
            00000000000000000000000000000000
            00000000000055555500000000000000
            00000000055544554444400000000000
            00000005544444554444444000000000
            00000044444444554444444400000000
            00000444444444444444444440000000
            00004444444444444444444444000000
            00014000122222222223310004100000
            00014001222222222222331004100000
            00014012222222222222233104100000
            00014121222222222222221314100000
            00014121122222222222211314100000
            00014122112222222222113314100000
            00001122288822222288823311000000
            00001122221222222221228311000000
            00001182222222222222228311000000
            00001182222222332222223311000000
            00001012222222322222233101000000
            00001018222222222222233101000000
            00000008221616161611331000000000
            00000001221111111111331000000000
            00000000121161616161310000000000
            00000000121111111111310000000000
            00000000012222222233100000000000
            00000000001111111111000000000000
            00000000000033333300000000000000
            00000000000033333300000000000000
            01555555555555555555555555551000
            01444444444444444444444444441000
            ",
        ),
        (
            "nuclear_t1001",
            Tier::Nuclear,
            1001,
            false,
            1.0,
            "\
            00000000005554455444440000000000
            00000000554444455444444400000000
            00000004444444455444444440000000
            00000044444444444444444444000000
            00000444444444444444444444400000
            00001400012222222222331000410000
            00001400112222222222231100410000
            00001401221122222222213310410000
            00001412122222222222222131410000
            00001412112222222222221131410000
            00001482211222222222221331410000
            00000182299999222299999331100000
            00000112299999222299999831100000
            00000118222222222222222831100000
            00000118222222233222222331100000
            00000101222222232222223310100000
            00000101821616161616113310100000
            00000000821111111111118100000000
            00000000121111111111118100000000
            00000000011111111111111000000000
            00000000011161616161611000000000
            00000000001222222223310000000000
            00000000000111111111100000000000
            00000000000003333330000000000000
            00000000000003333330000000000000
            00155555555555555555555555555100
            00144444444444444444444444444100
            00144444444444444444444444444100
            00144444444444444444444444444100
            00000000000000000000000000000000
            00000000000000000000000000000000
            00000000000000000000000000000000
            ",
        ),
        (
            "nuclear_t2500_progress0_5",
            Tier::Nuclear,
            2500,
            false,
            0.5,
            "\
            00000000000000000000000000000000
            00000000000000000000000000000000
            00000000000000000000000000000000
            00000000000005555550000000000000
            00000000005554455444440000000000
            00000000554444455444444400000000
            00000004444444455444444440000000
            00000044444444444444444444000000
            00000444444444444444444444400000
            00001400012222222222331000410000
            00001400112222222222231100410000
            00001401221122222222213310410000
            00001412122222222222222131410000
            00001412112222222222221131410000
            00001482211222222222221331410000
            00000182299999222299999331100000
            00000112299999222299999831100000
            00000118222222222222222831100000
            00000118222222233222222331100000
            00000101222222232222223310100000
            00000101821616161616113310100000
            00000000821111111111118100000000
            00000000121111111111118100000000
            00000000011111111111111000000000
            00000000011161616161611000000000
            00000000001222222223310000000000
            00000000000111111111100000000000
            00000000000003333330000000000000
            00000000000003333330000000000000
            00155555555555555555555555555100
            00144444444444444444444444444100
            00144444444444444444444444444100
            ",
        ),
    ];
}
