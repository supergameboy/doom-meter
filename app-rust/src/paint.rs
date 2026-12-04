//! 挂件绘制层：纯软件渲染，直接写 32bpp 预乘 BGRA 的 DIB 像素。
//!
//! 为什么不用 Direct2D：180×260 的画面每帧只有 4.7 万像素，软件合成足够快，
//! 而 D2D 的软件渲染目标会常驻几十 MB。绘制只依赖 GDI 的文字光栅化。
//!
//! 约定：所有坐标是 180×260 的逻辑坐标，`Canvas` 内部乘 DPI 缩放后落到像素；
//! 输出缓冲区是自上而下的 BGRA，alpha 已预乘（UpdateLayeredWindow 的要求）。

use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, RECT, SIZE};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, CreateFontW, DeleteDC, DeleteObject, DrawTextW,
    GetTextExtentPoint32W, SelectObject, SetBkMode, SetTextCharacterExtra, SetTextColor,
    BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, DRAW_TEXT_FORMAT, HDC, HFONT, HGDIOBJ,
    TRANSPARENT,
};

use crate::face;
use crate::model::{self, Tier};

/// 一帧绘制所需的视图状态
///
/// 动效进度统一用「1 = 已结束」表达：调用方在动画开始时置 0，随时间推到 1，
/// 绘制层用 `1 - 进度` 当强度，这样未触发的效果天然是 0。
pub struct ViewModel<'a> {
    /// 显示用怒气值（补间中可能与存储值不同）
    pub anger: i32,
    /// 显示用档位（由 `anger` 推导）
    pub tier: Tier,
    /// 底栏浮出进度：0 = 完全收起，1 = 完全展开
    pub hover_progress: f32,
    /// 指针在握条上
    pub grip_hover: bool,
    pub dragging: bool,
    pub hover_zero: bool,
    pub thumb_hover: bool,
    pub focused: bool,
    /// 本帧的脸部网格（由调用方按档位/时间/眨眼/抖动算好）
    pub grid: &'a [u8; face::GRID_LEN],
    pub toast: Option<&'a str>,
    pub toast_error: bool,
    pub scale: f32,
    /// 系统「减少动态效果」：关抖动、脉冲、扫描线，保留淡入淡出与表情切换
    pub reduced_motion: bool,
    /// 受击（点击头像）：闪红 + 水平抖动 + 数字上跳
    pub hit: f32,
    /// 跨档脉冲：屏内光晕 + 档位名闪现
    pub tier_flash: f32,
    /// 爆发（快捷键拉满）：脸放大回弹 + 红晕扩散
    pub burst: f32,
    /// 归零松弛：血色褪去 + 肩膀下沉
    pub relax: f32,
    /// 冷却结算：滑块与数字轻微下沉
    pub settle: f32,
    /// 到达端点：滑块回弹
    pub bounce: f32,
    /// 跨档像素溶解：1 = 已完成
    pub dissolve: f32,
    /// 溶解起点网格（上一档最后一帧）
    pub prev_grid: Option<&'a [u8; face::GRID_LEN]>,
}

const VIEW_W: f32 = 180.0;
const VIEW_H: f32 = 260.0;

const PANEL_IN: f32 = 4.0;
const PANEL_RIGHT: f32 = 176.0;
const PANEL_BOTTOM: f32 = 256.0;

const GRIP_TOP: f32 = 4.0;
const GRIP_BOTTOM: f32 = 28.0;

/// 屏幕（CRT 屏）：脸区容器，纵向与滑条轨道对齐
const SCREEN_X: f32 = 12.0;
const SCREEN_Y: f32 = 32.0;
const SCREEN_W: f32 = 136.0;
const SCREEN_H: f32 = 176.0;

const FACE_X: f32 = 16.0;
const FACE_Y: f32 = 56.0;
const FACE_SIZE: f32 = 128.0;
const FACE_CELL: f32 = 4.0;

const GLOW_CX: f32 = FACE_X + FACE_SIZE / 2.0;
const GLOW_CY: f32 = FACE_Y + FACE_SIZE / 2.0;
const GLOW_R: f32 = 96.0;
/// CSS radial-gradient 的透明停止点在 70%
const GLOW_STOP: f32 = 0.7;

const TRACK_X: f32 = 154.0;
const TRACK_W: f32 = 12.0;
const TRACK_TOP: f32 = 32.0;
const TRACK_BOTTOM: f32 = 208.0;

#[cfg(test)]
const FILL_TOP: f32 = 36.0;
const FILL_BOTTOM: f32 = 204.0;

const THUMB_CX: f32 = TRACK_X + TRACK_W / 2.0;
const TICK_X: f32 = 168.0;
const TICK_MINOR_W: f32 = 2.0;
const TICK_TIER_W: f32 = 5.0;

const BAR_X: f32 = 4.0;
const BAR_Y: f32 = 214.0;
const BAR_W: f32 = 172.0;
const BAR_H: f32 = 42.0;
/// 底栏浮出时的上滑距离
const BAR_SLIDE: f32 = 6.0;

const DIGIT_RIGHT: f32 = 61.0;
const DIGIT_TOP: f32 = 224.0;

const BG_DEEP: [u8; 4] = [0x0b, 0x0b, 0x0b, 0xff];
const BG_PANEL: [u8; 4] = [0x15, 0x15, 0x15, 0xff];
const METAL_1: [u8; 4] = [0x2a, 0x2a, 0x2a, 0xff];
const METAL_2: [u8; 4] = [0x3a, 0x3a, 0x3a, 0xff];
const METAL_HI: [u8; 4] = [0x5a, 0x5a, 0x5a, 0xff];
const BONE: [u8; 4] = [0xd8, 0xcf, 0xb8, 0xff];
const BONE_DIM: [u8; 4] = [0x9b, 0x94, 0x83, 0xff];
const BLOOD: [u8; 4] = [0xb3, 0x12, 0x1b, 0xff];
const BLOOD_HI: [u8; 4] = [0xe0, 0x3a, 0x2f, 0xff];
const AMBER: [u8; 4] = [0xd9, 0xa4, 0x41, 0xff];
const FOCUS: [u8; 4] = [0xf2, 0xe6, 0xc9, 0xff];
const INK: [u8; 4] = [0x00, 0x00, 0x00, 0xff];
const TRACK_BG: [u8; 4] = [0x1a, 0x1a, 0x1a, 0xff];
const RIVET: [u8; 4] = [0x4a, 0x4a, 0x4a, 0xff];
const RIVET_HI: [u8; 4] = [0x7c, 0x7c, 0x7c, 0xff];
const RIVET_LO: [u8; 4] = [0x24, 0x24, 0x24, 0xff];
const THUMB_HALO: [u8; 4] = [0xe0, 0x3a, 0x2f, 0x33];
const SCANLINE: [u8; 4] = [0x00, 0x00, 0x00, 0x17];
const SCANLINE_SCREEN: [u8; 4] = [0x00, 0x00, 0x00, 0x2e];
const GRID_LINE: [u8; 4] = [0xff, 0xff, 0xff, 0x03];
const FILL_STRIPE: [u8; 4] = [0x00, 0x00, 0x00, 0x73];
const FILL_EDGE_HI: [u8; 4] = [0xff, 0x8a, 0x6a, 0x66];
const FILL_EDGE_LO: [u8; 4] = [0x00, 0x00, 0x00, 0x5a];
const BAR_BG: [u8; 4] = [0x0b, 0x0b, 0x0b, 0xf0];
const TOAST_BG: [u8; 4] = [0x0b, 0x0b, 0x0b, 0xf5];
const GRIP_HILITE: [u8; 4] = [0x8a, 0x8a, 0x8a, 0x2c];
const SCREEN_VIGNETTE: [u8; 4] = [0x00, 0x00, 0x00, 0x38];
const HIT_FLASH: [u8; 4] = [0xff, 0x2a, 0x1e, 0xff];

/// 逻辑矩形（右下开区间）
#[derive(Clone, Copy)]
struct Rect {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
}

impl Rect {
    const fn new(x0: f32, y0: f32, x1: f32, y1: f32) -> Self {
        Self { x0, y0, x1, y1 }
    }
}

/// 屏幕区域与面板内容区（光效裁剪范围）
const SCREEN_RECT: Rect = Rect::new(
    SCREEN_X,
    SCREEN_Y,
    SCREEN_X + SCREEN_W,
    SCREEN_Y + SCREEN_H,
);
const PANEL_RECT: Rect = Rect::new(
    PANEL_IN + 1.0,
    PANEL_IN + 1.0,
    PANEL_RIGHT - 1.0,
    PANEL_BOTTOM - 1.0,
);

// 脸必须完整落在屏幕内：构图约束在编译期保证
const _: () = {
    assert!(FACE_X >= SCREEN_X && FACE_X + FACE_SIZE <= SCREEN_X + SCREEN_W);
    assert!(FACE_Y >= SCREEN_Y && FACE_Y + FACE_SIZE <= SCREEN_Y + SCREEN_H);
};

/// 文字样式：字号（逻辑 px）、字重、字体族
#[derive(Clone, Copy, PartialEq, Eq)]
enum TextStyle {
    /// 顶部标题：Consolas 9px 600，字距 1.5px，居中
    Title,
    /// 底栏档位：雅黑 12px 500，字距 0.5px
    Label,
    /// 归零按钮：雅黑 12px 500，居中
    Button,
    /// toast：雅黑 12px 400
    Toast,
}

impl TextStyle {
    fn face(self) -> &'static str {
        match self {
            TextStyle::Title => "Consolas",
            _ => "Microsoft YaHei UI",
        }
    }

    fn height_px(self) -> f32 {
        match self {
            TextStyle::Title => 9.0,
            _ => 12.0,
        }
    }

    fn weight(self) -> i32 {
        match self {
            TextStyle::Title => 600,
            TextStyle::Label | TextStyle::Button => 500,
            TextStyle::Toast => 400,
        }
    }

    fn spacing(self) -> f32 {
        match self {
            TextStyle::Title => 1.5,
            TextStyle::Label | TextStyle::Button => 0.5,
            TextStyle::Toast => 0.0,
        }
    }

    fn centered(self) -> bool {
        matches!(self, TextStyle::Title | TextStyle::Button)
    }
}

// ---------------------------------------------------------------------------
// 对外入口
// ---------------------------------------------------------------------------

/// 背景层缓存：面板、握条、铆钉与档位辉光只在档位/缩放变化时重画。
///
/// 每帧先 `copy_from_slice` 复制整张背景（180×260×4 ≈ 187KB），
/// 再画脸、滑条、底栏这些动态部分。相比逐像素重画网格与扫描线，
/// 空闲期 CPU 能降一个数量级。
pub struct Background {
    pixels: Vec<u8>,
    width: usize,
    height: usize,
    tier: Tier,
    scale: f32,
    reduced_motion: bool,
}

impl Background {
    pub fn new() -> Self {
        Self {
            pixels: Vec::new(),
            width: 0,
            height: 0,
            tier: Tier::Calm,
            scale: 0.0,
            reduced_motion: false,
        }
    }

    /// 取到背景像素；尺寸、档位、缩放或动效偏好变化时重建。
    pub fn pixels(
        &mut self,
        width: usize,
        height: usize,
        tier: Tier,
        scale: f32,
        reduced_motion: bool,
    ) -> &[u8] {
        let scale = normalise_scale(scale);
        let rebuild = self.width != width
            || self.height != height
            || self.tier != tier
            || (self.scale - scale).abs() > f32::EPSILON
            || self.reduced_motion != reduced_motion;
        if rebuild {
            self.pixels.resize(width * height * 4, 0);
            let mut canvas = Canvas {
                pixels: &mut self.pixels,
                width,
                height,
                scale,
            };
            canvas.clear();
            draw_panel(&mut canvas, reduced_motion);
            draw_grip(&mut canvas);
            draw_screen(&mut canvas, tier, reduced_motion);
            self.width = width;
            self.height = height;
            self.tier = tier;
            self.scale = scale;
            self.reduced_motion = reduced_motion;
        }
        &self.pixels
    }
}

impl Default for Background {
    fn default() -> Self {
        Self::new()
    }
}

/// 把整帧画进 `buffer`（`width × height` 的 32bpp 预乘 BGRA）。
/// `background` 由调用方持有并复用；首帧或档位变化时自动重建。
pub fn render(
    buffer: &mut [u8],
    width: usize,
    height: usize,
    view: &ViewModel<'_>,
    background: &mut Background,
) -> Result<(), String> {
    if width == 0 || height == 0 || buffer.len() < width * height * 4 {
        return Err("绘制缓冲区尺寸不合法".to_string());
    }
    let scale = normalise_scale(view.scale);
    let backdrop = background.pixels(width, height, view.tier, scale, view.reduced_motion);
    buffer[..width * height * 4].copy_from_slice(backdrop);
    let mut canvas = Canvas {
        pixels: buffer,
        width,
        height,
        scale,
    };
    paint_dynamic(&mut canvas, view);
    Ok(())
}

fn normalise_scale(scale: f32) -> f32 {
    if !scale.is_finite() || scale <= 0.0 {
        return 1.0;
    }
    scale.clamp(0.5, 4.0)
}

// ---------------------------------------------------------------------------
// 画布：预乘 BGRA 的像素写入
// ---------------------------------------------------------------------------

struct Canvas<'a> {
    pixels: &'a mut [u8],
    width: usize,
    height: usize,
    scale: f32,
}

impl Canvas<'_> {
    fn clear(&mut self) {
        self.pixels.fill(0);
    }

    /// 逻辑坐标 → 像素坐标
    fn px(&self, value: f32) -> i32 {
        (value * self.scale).round() as i32
    }

    /// 预乘后做 source-over 合成
    fn put(&mut self, x: i32, y: i32, rgba: [u8; 4]) {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return;
        }
        let alpha = rgba[3] as u32;
        if alpha == 0 {
            return;
        }
        let index = (y as usize * self.width + x as usize) * 4;
        let pixel = &mut self.pixels[index..index + 4];
        // 源颜色预乘。注意缓冲区是 BGRA：像素 [B, G, R, A]，输入色是 RGBA。
        let source = [rgba[2], rgba[1], rgba[0]];
        if alpha == 255 {
            // 不透明源直接覆盖，省掉每像素 3 次除法（脸/轨道的主路径）
            pixel[0] = source[0];
            pixel[1] = source[1];
            pixel[2] = source[2];
            pixel[3] = 255;
            return;
        }
        let inverse = 255 - alpha;
        for channel in 0..3 {
            let src = (source[channel] as u32 * alpha + 127) / 255;
            let dst = pixel[channel] as u32;
            pixel[channel] = (src + (dst * inverse + 127) / 255).min(255) as u8;
        }
        let dst_alpha = pixel[3] as u32;
        pixel[3] = (alpha + (dst_alpha * inverse + 127) / 255).min(255) as u8;
    }

    /// 逻辑矩形填充（右下边界开区间）
    fn fill(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, rgba: [u8; 4]) {
        self.fill_alpha(x0, y0, x1, y1, rgba, 1.0);
    }

    /// 带整体不透明度系数的矩形填充
    fn fill_alpha(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, rgba: [u8; 4], opacity: f32) {
        if rgba[3] == 0 || opacity <= 0.0 {
            return;
        }
        let color = if opacity >= 1.0 {
            rgba
        } else {
            scale_alpha(rgba, opacity)
        };
        let ax = self.px(x0).max(0);
        let ay = self.px(y0).max(0);
        let bx = self.px(x1).min(self.width as i32);
        let by = self.px(y1).min(self.height as i32);
        if ax >= bx || ay >= by {
            return;
        }
        if color[3] == 255 {
            // 不透明矩形按行批量写入，避免逐像素边界判断与混合
            let bgra = [color[2], color[1], color[0], 255];
            let row_bytes = self.width * 4;
            let start_x = ax as usize * 4;
            let end_x = bx as usize * 4;
            for y in ay as usize..by as usize {
                let row = &mut self.pixels[y * row_bytes + start_x..y * row_bytes + end_x];
                for pixel in row.chunks_exact_mut(4) {
                    pixel.copy_from_slice(&bgra);
                }
            }
            return;
        }
        for y in ay..by {
            for x in ax..bx {
                self.put(x, y, color);
            }
        }
    }

    /// 圆角矩形：四角按到角心的距离算覆盖度，得到 1px 抗锯齿
    fn fill_round(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, radius: f32, rgba: [u8; 4]) {
        let radius = (radius * self.scale).max(0.0);
        let ax = self.px(x0);
        let ay = self.px(y0);
        let bx = self.px(x1);
        let by = self.px(y1);
        for y in ay..by {
            for x in ax..bx {
                let cx = (x as f32 + 0.5).clamp(ax as f32 + radius, bx as f32 - radius);
                let cy = (y as f32 + 0.5).clamp(ay as f32 + radius, by as f32 - radius);
                let dx = x as f32 + 0.5 - cx;
                let dy = y as f32 + 0.5 - cy;
                let distance = (dx * dx + dy * dy).sqrt();
                let coverage = (radius + 0.5 - distance).clamp(0.0, 1.0);
                if coverage > 0.0 {
                    self.put(x, y, scale_alpha(rgba, coverage));
                }
            }
        }
    }

    /// 径向辉光，限制在给定矩形内（屏幕区域）
    fn radial_glow_in(
        &mut self,
        area: Rect,
        cx: f32,
        cy: f32,
        radius: f32,
        rgba: [u8; 4],
    ) {
        if rgba[3] == 0 {
            return;
        }
        let inner = radius * GLOW_STOP;
        let ax = self.px(area.x0).max(0);
        let ay = self.px(area.y0).max(0);
        let bx = self.px(area.x1).min(self.width as i32);
        let by = self.px(area.y1).min(self.height as i32);
        let center_x = cx * self.scale;
        let center_y = cy * self.scale;
        let inner_px = inner * self.scale;
        for y in ay..by {
            for x in ax..bx {
                let dx = x as f32 + 0.5 - center_x;
                let dy = y as f32 + 0.5 - center_y;
                let distance = (dx * dx + dy * dy).sqrt();
                let factor = 1.0 - distance / inner_px;
                if factor <= 0.0 {
                    continue;
                }
                self.put(x, y, scale_alpha(rgba, factor));
            }
        }
    }

    /// 冲击环：以 (cx, cy) 为心、半径 radius、粗 width 的圆环，限制在矩形内
    fn ring(
        &mut self,
        area: Rect,
        cx: f32,
        cy: f32,
        radius: f32,
        width: f32,
        rgba: [u8; 4],
    ) {
        if rgba[3] == 0 || radius <= 0.0 {
            return;
        }
        let ax = self.px(area.x0).max(0);
        let ay = self.px(area.y0).max(0);
        let bx = self.px(area.x1).min(self.width as i32);
        let by = self.px(area.y1).min(self.height as i32);
        let center_x = cx * self.scale;
        let center_y = cy * self.scale;
        let radius_px = radius * self.scale;
        let half = (width * self.scale / 2.0).max(0.5);
        for y in ay..by {
            for x in ax..bx {
                let dx = x as f32 + 0.5 - center_x;
                let dy = y as f32 + 0.5 - center_y;
                let distance = (dx * dx + dy * dy).sqrt();
                let coverage = (half + 0.5 - (distance - radius_px).abs()).clamp(0.0, 1.0);
                if coverage > 0.0 {
                    self.put(x, y, scale_alpha(rgba, coverage));
                }
            }
        }
    }

    /// 按像素行画一条 1px 横线（分段缝这类需要精确对齐的细节）
    fn row(&mut self, x0: f32, x1: f32, row: i32, rgba: [u8; 4]) {
        let y = row as f32 / self.scale;
        self.fill(x0, y, x1, y + 1.0 / self.scale, rgba);
    }
}

/// 按系数缩放 alpha（四舍五入）
fn scale_alpha(rgba: [u8; 4], factor: f32) -> [u8; 4] {
    let factor = factor.clamp(0.0, 1.0);
    [
        rgba[0],
        rgba[1],
        rgba[2],
        (rgba[3] as f32 * factor).round().clamp(0.0, 255.0) as u8,
    ]
}

// ---------------------------------------------------------------------------
// 图层
// ---------------------------------------------------------------------------

fn paint_dynamic(canvas: &mut Canvas<'_>, view: &ViewModel<'_>) {
    let anger = model::clamp_anger(view.anger as f64);
    if view.grip_hover {
        canvas.fill_alpha(
            PANEL_IN + 1.0,
            GRIP_TOP + 1.0,
            PANEL_RIGHT - 1.0,
            GRIP_BOTTOM - 1.0,
            GRIP_HILITE,
            1.0,
        );
    }
    draw_screen_fx(canvas, view);
    draw_face(canvas, view);
    draw_slider(canvas, view, anger);
    if view.hover_progress > 0.0 {
        draw_bar(canvas, view, anger);
    }
    if let Some(toast) = view.toast {
        draw_toast(canvas, toast, view.toast_error);
    }
    draw_corner_rivets(canvas);
}

/// 屏幕内的动态光效：跨档脉冲、爆发红晕与冲击环、受击闪红
fn draw_screen_fx(canvas: &mut Canvas<'_>, view: &ViewModel<'_>) {
    if view.reduced_motion {
        return;
    }

    let pulse = 1.0 - view.tier_flash;
    if pulse > 0.0 {
        let accent = face::accent(view.tier);
        canvas.radial_glow_in(
            SCREEN_RECT,
            GLOW_CX,
            GLOW_CY,
            GLOW_R,
            scale_alpha(accent, 0.5 * pulse),
        );
    }

    let burst = 1.0 - view.burst;
    if burst > 0.0 {
        let accent = face::accent(Tier::Nuclear);
        let radius = GLOW_R * (0.75 + 1.15 * view.burst);
        canvas.radial_glow_in(
            PANEL_RECT,
            GLOW_CX,
            GLOW_CY,
            radius,
            scale_alpha(accent, 0.55 * burst),
        );
        canvas.ring(
            PANEL_RECT,
            GLOW_CX,
            GLOW_CY,
            radius * 0.82,
            2.0,
            scale_alpha(accent, 0.8 * burst),
        );
    }

    let hit = 1.0 - view.hit;
    if hit > 0.0 {
        canvas.fill_alpha(
            SCREEN_RECT.x0,
            SCREEN_RECT.y0,
            SCREEN_RECT.x1,
            SCREEN_RECT.y1,
            HIT_FLASH,
            0.12 * hit,
        );
    }
}

/// 屏幕（背景层）：斜面边框 + 屏底 + 档位辉光 + 扫描线 + 暗角
fn draw_screen(canvas: &mut Canvas<'_>, tier: Tier, reduced_motion: bool) {
    let x0 = SCREEN_X;
    let y0 = SCREEN_Y;
    let x1 = SCREEN_X + SCREEN_W;
    let y1 = SCREEN_Y + SCREEN_H;

    canvas.fill(x0 - 1.0, y0 - 1.0, x1 + 1.0, y0, METAL_2);
    canvas.fill(x0 - 1.0, y0 - 1.0, x0, y1 + 1.0, METAL_2);
    canvas.fill(x0 - 1.0, y1, x1 + 1.0, y1 + 1.0, INK);
    canvas.fill(x1, y0 - 1.0, x1 + 1.0, y1 + 1.0, INK);

    canvas.fill(x0, y0, x1, y1, BG_DEEP);

    let glow_alpha = face::glow_alpha(tier);
    if glow_alpha > 0.001 {
        let accent = face::accent(tier);
        canvas.radial_glow_in(
            SCREEN_RECT,
            GLOW_CX,
            GLOW_CY,
            GLOW_R,
            [
                accent[0],
                accent[1],
                accent[2],
                (glow_alpha * 255.0).round() as u8,
            ],
        );
    }

    if !reduced_motion {
        let mut y = y0;
        while y < y1 {
            canvas.fill(x0, y, x1, y + 1.0, SCANLINE_SCREEN);
            y += 3.0;
        }
    }

    // 暗角：四边向内收 6px 的渐暗带
    for step in 0..6 {
        let fade = 1.0 - step as f32 / 6.0;
        let color = scale_alpha(SCREEN_VIGNETTE, fade);
        let inset = step as f32;
        canvas.fill(x0 + inset, y0 + inset, x1 - inset, y0 + inset + 1.0, color);
        canvas.fill(x0 + inset, y1 - inset - 1.0, x1 - inset, y1 - inset, color);
        canvas.fill(x0 + inset, y0 + inset, x0 + inset + 1.0, y1 - inset, color);
        canvas.fill(x1 - inset - 1.0, y0 + inset, x1 - inset, y1 - inset, color);
    }
}

/// 1. 面板：2px 立体边框 + 底色 + 顶部微亮 + 1px 内描边 + 网格 / 扫描线
fn draw_panel(canvas: &mut Canvas<'_>, reduced_motion: bool) {
    canvas.fill(2.0, 2.0, VIEW_W - 2.0, PANEL_IN, METAL_HI);
    canvas.fill(2.0, 2.0, PANEL_IN, VIEW_H - 2.0, METAL_HI);
    canvas.fill(2.0, VIEW_H - PANEL_IN, VIEW_W - 2.0, VIEW_H - 2.0, BG_DEEP);
    canvas.fill(VIEW_W - PANEL_IN, 2.0, VIEW_W - 2.0, VIEW_H - 2.0, BG_DEEP);
    canvas.fill(PANEL_IN, PANEL_IN, PANEL_RIGHT, PANEL_BOTTOM, BG_PANEL);

    // 光从左上来：面板上半部叠一层很淡的亮带
    let bands = 6;
    let band_h = (PANEL_BOTTOM - PANEL_IN) / bands as f32;
    for band in 0..bands {
        let fade = 1.0 - band as f32 / bands as f32;
        let y = PANEL_IN + band as f32 * band_h;
        canvas.fill_alpha(
            PANEL_IN + 1.0,
            y,
            PANEL_RIGHT - 1.0,
            y + band_h,
            [0xff, 0xff, 0xff, 0xff],
            0.045 * fade,
        );
    }

    canvas.fill(PANEL_IN, PANEL_IN, PANEL_RIGHT, PANEL_IN + 1.0, INK);
    canvas.fill(PANEL_IN, PANEL_IN, PANEL_IN + 1.0, PANEL_BOTTOM, INK);
    canvas.fill(PANEL_IN, PANEL_BOTTOM - 1.0, PANEL_RIGHT, PANEL_BOTTOM, INK);
    canvas.fill(PANEL_RIGHT - 1.0, PANEL_IN, PANEL_RIGHT, PANEL_BOTTOM, INK);

    let mut x = PANEL_IN + 1.0;
    while x < PANEL_RIGHT - 1.0 {
        canvas.fill(x, PANEL_IN + 1.0, x + 1.0, PANEL_BOTTOM - 1.0, GRID_LINE);
        x += 2.0;
    }
    let mut y = PANEL_IN + 1.0;
    while y < PANEL_BOTTOM - 1.0 {
        canvas.fill(PANEL_IN + 1.0, y, PANEL_RIGHT - 1.0, y + 1.0, GRID_LINE);
        y += 2.0;
    }
    if !reduced_motion {
        let mut y = PANEL_IN;
        while y < PANEL_BOTTOM {
            canvas.fill(PANEL_IN + 1.0, y, PANEL_RIGHT - 1.0, y + 1.0, SCANLINE);
            y += 3.0;
        }
    }
}

/// 2. 顶部握条：底色 + 上下描边 + 三颗铆钉 + 标题
fn draw_grip(canvas: &mut Canvas<'_>) {
    canvas.fill(PANEL_IN, GRIP_TOP, PANEL_RIGHT, GRIP_TOP + 1.0, METAL_HI);
    canvas.fill(PANEL_IN, GRIP_BOTTOM - 1.0, PANEL_RIGHT, GRIP_BOTTOM, INK);
    canvas.fill(
        PANEL_IN,
        GRIP_TOP + 1.0,
        PANEL_RIGHT,
        GRIP_BOTTOM - 1.0,
        METAL_1,
    );
    for offset in [4.0f32, 14.0, 24.0] {
        rivet(canvas, PANEL_IN + offset, GRIP_TOP + 10.0);
    }
    draw_text(
        canvas,
        "DOOM METER",
        TextSpec {
            x: PANEL_IN,
            y: GRIP_TOP,
            w: PANEL_RIGHT - PANEL_IN,
            h: GRIP_BOTTOM - GRIP_TOP,
            style: TextStyle::Title,
            rgba: BONE,
            ellipsis: false,
        },
    );
}

/// 3. 脸：像素网格（跨档溶解 / 爆发缩放 / 受击抖动 / 归零下沉），辉光在背景层
fn draw_face(canvas: &mut Canvas<'_>, view: &ViewModel<'_>) {
    let grid = view.grid;

    // 爆发缩放：以脸心为原点放大再回弹
    let burst_scale = if view.reduced_motion {
        1.0
    } else {
        1.0 + 0.05 * (view.burst * std::f32::consts::PI).sin()
    };
    let cell = FACE_CELL * burst_scale;
    let size = FACE_SIZE * burst_scale;
    let grow = (size - FACE_SIZE) / 2.0;

    let (shake_x, sink) = if view.reduced_motion {
        (0.0, 0.0)
    } else {
        (hit_shake(view.hit), (2.0 * (1.0 - view.relax)).round())
    };
    let origin_x = FACE_X - grow + shake_x;
    let origin_y = FACE_Y - grow + sink;

    if view.dissolve < 1.0 {
        if let Some(prev) = view.prev_grid {
            for row in 0..face::SIZE {
                let shade = FACE_SHADE_BY_ROW.get(row).copied().unwrap_or(1.0);
                for col in 0..face::SIZE {
                    let index = if cell_threshold(row, col) < view.dissolve {
                        grid[row * face::SIZE + col]
                    } else {
                        prev[row * face::SIZE + col]
                    };
                    let color = face::palette(index);
                    if color[3] == 0 {
                        continue;
                    }
                    let color = if shade < 1.0 { darken(color, shade) } else { color };
                    let x = origin_x + col as f32 * cell;
                    let y = origin_y + row as f32 * cell;
                    canvas.fill(x, y, x + cell, y + cell, color);
                }
            }
        } else {
            draw_face_grid(canvas, grid, origin_x, origin_y, cell);
        }
    } else {
        draw_face_grid(canvas, grid, origin_x, origin_y, cell);
    }
}

/// 顶部 4 行网格的头盔阴影系数（等价于原来 16px 渐变压暗的逐行均值）
const FACE_SHADE_BY_ROW: [f32; 4] = [0.6695, 0.826, 0.932, 0.988];

/// 逐行绘制 32×32 网格，同色游程合并；顶部 4 行按头盔阴影压暗
fn draw_face_grid(
    canvas: &mut Canvas<'_>,
    grid: &[u8; face::GRID_LEN],
    origin_x: f32,
    origin_y: f32,
    cell: f32,
) {
    for row in 0..face::SIZE {
        let y0 = origin_y + row as f32 * cell;
        let shade = FACE_SHADE_BY_ROW.get(row).copied().unwrap_or(1.0);
        let mut col = 0;
        while col < face::SIZE {
            let index = grid[row * face::SIZE + col];
            if index == 0 {
                col += 1;
                continue;
            }
            let start = col;
            while col < face::SIZE && grid[row * face::SIZE + col] == index {
                col += 1;
            }
            let color = face::palette(index);
            if color[3] == 0 {
                continue;
            }
            let color = if shade < 1.0 { darken(color, shade) } else { color };
            canvas.fill(
                origin_x + start as f32 * cell,
                y0,
                origin_x + col as f32 * cell,
                y0 + cell,
                color,
            );
        }
    }
}

/// 颜色整体压暗（alpha 不变）
fn darken(color: [u8; 4], factor: f32) -> [u8; 4] {
    [
        (color[0] as f32 * factor).round().clamp(0.0, 255.0) as u8,
        (color[1] as f32 * factor).round().clamp(0.0, 255.0) as u8,
        (color[2] as f32 * factor).round().clamp(0.0, 255.0) as u8,
        color[3],
    ]
}

/// 受击水平抖动：±2px，按 4 段交替方向并随进度衰减
fn hit_shake(progress: f32) -> f32 {
    let strength = 1.0 - progress;
    if strength <= 0.0 {
        return 0.0;
    }
    let step = (progress * 4.0) as i32;
    let direction = if step % 2 == 0 { 1.0 } else { -1.0 };
    (2.0 * strength * direction).round()
}

/// 溶解阈值：每个格子一个稳定的伪随机值
fn cell_threshold(row: usize, col: usize) -> f32 {
    let mut x = (row as u32)
        .wrapping_mul(73_856_093)
        .wrapping_add((col as u32).wrapping_mul(19_349_663))
        ^ 0x9e37_79b9;
    x ^= x >> 13;
    x = x.wrapping_mul(0x5bd1_e995);
    x ^= x >> 15;
    (x % 1000) as f32 / 1000.0
}

/// 4. 滑条：分段血条轨道 → 渐变填充 → 档位刻线 → 滑块
fn draw_slider(canvas: &mut Canvas<'_>, view: &ViewModel<'_>, anger: i32) {
    let accent = face::accent(view.tier);
    let x0 = TRACK_X;
    let x1 = TRACK_X + TRACK_W;

    canvas.fill(x0 - 1.0, TRACK_TOP - 1.0, x1 + 1.0, TRACK_BOTTOM + 1.0, INK);
    canvas.fill(x0, TRACK_TOP, x1, TRACK_BOTTOM, TRACK_BG);
    // 槽内左侧暗线，形成凹陷
    canvas.fill(x0, TRACK_TOP, x0 + 1.0, TRACK_BOTTOM, over(TRACK_BG, [0, 0, 0, 0x50]));

    if anger > 0 {
        let top = slider_y(anger);
        let span = (FILL_BOTTOM - top).max(1.0);
        let mut y = top;
        while y < FILL_BOTTOM {
            let ratio = ((FILL_BOTTOM - y) / span).clamp(0.0, 1.0);
            let mut color = mix(BLOOD, accent, ratio);
            if ((FILL_BOTTOM as i32 - y as i32) % 4) == 3 {
                color = over(color, FILL_STRIPE);
            }
            if view.relax < 1.0 {
                // 归零时血色褪去
                color = mix(color, METAL_2, 0.6 * (1.0 - view.relax));
            }
            canvas.fill(x0, y, x1, y + 1.0, color);
            y += 1.0;
        }
        // 左亮右暗，让血条有体积
        canvas.fill_alpha(x0, top, x0 + 1.0, FILL_BOTTOM, FILL_EDGE_HI, 1.0);
        canvas.fill_alpha(x1 - 1.0, top, x1, FILL_BOTTOM, FILL_EDGE_LO, 1.0);
    }

    // 分段缝：档位下界处断开 1px
    for bound in [20, 40, 60, 80] {
        let row = canvas.px(slider_y(bound));
        canvas.row(x0, x1, row, INK);
    }

    // 刻度：档位线加长并用该档强调色，端点用骨色
    for value in (0..=100).step_by(10) {
        let y = slider_y(value);
        let (width, color) = match value {
            20 => (TICK_TIER_W, face::accent(Tier::Irritated)),
            40 => (TICK_TIER_W, face::accent(Tier::Angry)),
            60 => (TICK_TIER_W, face::accent(Tier::Furious)),
            80 => (TICK_TIER_W, face::accent(Tier::Nuclear)),
            0 | 100 => (3.0, BONE_DIM),
            _ => (TICK_MINOR_W, METAL_HI),
        };
        canvas.fill(TICK_X, y, TICK_X + width, y + 1.0, color);
    }

    draw_thumb(canvas, view, anger);
}

/// 5. 滑块：默认 16×9，悬停 18×11 + 光晕，拖动中 14×8，focus 加外框；端点回弹、结算下沉
fn draw_thumb(canvas: &mut Canvas<'_>, view: &ViewModel<'_>, anger: i32) {
    let mut center_y = slider_y(anger);
    if !view.reduced_motion {
        if view.bounce < 1.0 {
            center_y -= 2.0 * (view.bounce * std::f32::consts::PI).sin();
        }
        if view.settle < 1.0 {
            center_y += 1.0 * (1.0 - view.settle);
        }
    }
    let (width, height) = if view.dragging {
        (14.0, 8.0)
    } else if view.thumb_hover || view.focused {
        (18.0, 11.0)
    } else {
        (16.0, 9.0)
    };
    let left = (THUMB_CX - width / 2.0).round();
    let top = (center_y - height / 2.0).round();
    let right = left + width;
    let bottom = top + height;

    if view.thumb_hover {
        canvas.fill_round(
            left - 3.0,
            top - 3.0,
            right + 3.0,
            bottom + 3.0,
            4.0,
            THUMB_HALO,
        );
    }

    canvas.fill_round(left, top, right, bottom, 2.0, INK);
    canvas.fill_round(left + 1.0, top + 1.0, right - 1.0, bottom - 1.0, 1.0, BONE);
    canvas.fill(left + 1.0, top + 3.0, right - 1.0, top + 5.0, BLOOD);

    if view.focused {
        canvas.fill(left - 4.0, top - 4.0, right + 4.0, top - 2.0, FOCUS);
        canvas.fill(left - 4.0, bottom + 2.0, right + 4.0, bottom + 4.0, FOCUS);
        canvas.fill(left - 4.0, top - 4.0, left - 2.0, bottom + 4.0, FOCUS);
        canvas.fill(right + 2.0, top - 4.0, right + 4.0, bottom + 4.0, FOCUS);
    }
}

/// 6. 底栏：像素数字 + 档位色条 + 档位文字 + 归零按钮；按浮出进度上滑并淡入
fn draw_bar(canvas: &mut Canvas<'_>, view: &ViewModel<'_>, anger: i32) {
    let progress = ease_out(view.hover_progress);
    if progress <= 0.0 {
        return;
    }
    let accent = face::accent(view.tier);
    let top = BAR_Y + (1.0 - progress) * BAR_SLIDE;

    canvas.fill_alpha(BAR_X, top, BAR_X + BAR_W, top + BAR_H, BAR_BG, progress);
    canvas.fill_alpha(BAR_X, top, BAR_X + BAR_W, top + 2.0, accent, progress);

    // 数字：受击上跳、结算下沉
    let mut digit_top = DIGIT_TOP + (top - BAR_Y);
    if !view.reduced_motion {
        if view.hit < 1.0 {
            digit_top -= (2.0 * (1.0 - view.hit)).round();
        }
        if view.settle < 1.0 {
            digit_top += 1.0 * (1.0 - view.settle);
        }
    }
    for (x, y, w, h) in pixel_number_cells(anger, DIGIT_RIGHT, digit_top) {
        canvas.fill_alpha(x, y, x + w, y + h, BONE, progress);
    }

    canvas.fill_alpha(
        BAR_X + 60.0,
        top + 16.0,
        BAR_X + 62.0,
        top + 26.0,
        accent,
        progress,
    );

    // 档位名：跨档时闪一下强调色并压一条下划线
    let flash = if view.reduced_motion {
        0.0
    } else {
        1.0 - view.tier_flash
    };
    let label_color = scale_alpha(mix(BONE, accent, flash), progress);
    draw_text(
        canvas,
        view.tier.label(),
        TextSpec {
            x: BAR_X + 66.0,
            y: top,
            w: 54.0,
            h: BAR_H,
            style: TextStyle::Label,
            rgba: label_color,
            ellipsis: false,
        },
    );
    if flash > 0.0 {
        canvas.fill_alpha(
            BAR_X + 66.0,
            top + 30.0,
            BAR_X + 90.0,
            top + 31.0,
            accent,
            flash * progress,
        );
    }

    // 归零按钮
    let (left, offset_top) = (124.0, 9.0);
    let (right, offset_bottom) = (left + 40.0, offset_top + 24.0);
    let background = if view.hover_zero { METAL_2 } else { METAL_1 };
    canvas.fill_alpha(
        BAR_X + left,
        top + offset_top,
        BAR_X + right,
        top + offset_bottom,
        background,
        progress,
    );
    canvas.fill_alpha(
        BAR_X + left,
        top + offset_top,
        BAR_X + right,
        top + offset_top + 1.0,
        METAL_HI,
        progress,
    );
    canvas.fill_alpha(
        BAR_X + left,
        top + offset_top,
        BAR_X + left + 1.0,
        top + offset_bottom,
        METAL_HI,
        progress,
    );
    canvas.fill_alpha(
        BAR_X + left,
        top + offset_bottom - 1.0,
        BAR_X + right,
        top + offset_bottom,
        INK,
        progress,
    );
    canvas.fill_alpha(
        BAR_X + right - 1.0,
        top + offset_top,
        BAR_X + right,
        top + offset_bottom,
        INK,
        progress,
    );

    let zero_color = if anger == 0 { BONE_DIM } else { BONE };
    draw_text(
        canvas,
        "归零",
        TextSpec {
            x: BAR_X + left,
            y: top + offset_top,
            w: 40.0,
            h: 24.0,
            style: TextStyle::Button,
            rgba: scale_alpha(zero_color, progress),
            ellipsis: false,
        },
    );
}

/// 底栏浮出缓动：先快后慢
fn ease_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t) * (1.0 - t)
}

/// 7. toast：盖在底栏位置，左侧 3px 竖条 + 12px 文字
fn draw_toast(canvas: &mut Canvas<'_>, toast: &str, error: bool) {
    let accent = if error { BLOOD_HI } else { AMBER };
    canvas.fill(BAR_X, BAR_Y, BAR_X + BAR_W, BAR_Y + BAR_H, TOAST_BG);
    canvas.fill(BAR_X, BAR_Y, BAR_X + 3.0, BAR_Y + BAR_H, accent);
    draw_text(
        canvas,
        toast,
        TextSpec {
            x: BAR_X + 11.0,
            y: BAR_Y,
            w: BAR_W - 11.0 - 8.0,
            h: BAR_H,
            style: TextStyle::Toast,
            rgba: BONE,
            ellipsis: true,
        },
    );
}

/// 8. 四角铆钉
fn draw_corner_rivets(canvas: &mut Canvas<'_>) {
    for (x, y) in [(6.0, 6.0), (170.0, 6.0), (6.0, 250.0), (170.0, 250.0)] {
        rivet(canvas, x, y);
    }
}

/// 4×4 圆头铆钉：左上高光、右下暗边
fn rivet(canvas: &mut Canvas<'_>, x: f32, y: f32) {
    canvas.fill(x, y + 1.0, x + 4.0, y + 3.0, RIVET);
    canvas.fill(x + 1.0, y, x + 3.0, y + 4.0, RIVET);
    canvas.fill(x + 1.0, y + 1.0, x + 2.0, y + 2.0, RIVET_HI);
    canvas.fill(x + 2.0, y + 2.0, x + 3.0, y + 3.0, RIVET_LO);
}

// ---------------------------------------------------------------------------
// 文字：GDI 光栅化成灰度覆盖，再按颜色合成进画布
// ---------------------------------------------------------------------------

/// 文字光栅化的临时表面（复用一块内存 DIB）
struct TextSurface {
    hdc: HDC,
    bitmap: windows::Win32::Graphics::Gdi::HBITMAP,
    previous: HGDIOBJ,
    bits: *mut u8,
    width: i32,
    height: i32,
    font: Option<HFONT>,
    font_key: (u8, i32),
}

impl TextSurface {
    fn ensure(width: i32, height: i32) -> Option<&'static mut Self> {
        TEXT_SURFACE.with(|slot| {
            let slot = slot.get();
            // SAFETY: 单线程使用；slot 指向 thread_local 里的稳定地址
            let surface = unsafe { &mut *slot };
            if surface.width < width || surface.height < height || surface.hdc.is_invalid() {
                let new_width = width.max(64);
                let new_height = height.max(24);
                match Self::create(new_width, new_height) {
                    Some(mut created) => {
                        // 保留已缓存的字体，避免重复创建
                        created.font = surface.font.take();
                        created.font_key = surface.font_key;
                        if !surface.hdc.is_invalid() {
                            unsafe {
                                Self::destroy(surface);
                            }
                        }
                        *surface = created;
                    }
                    None => {
                        if surface.hdc.is_invalid() {
                            return None;
                        }
                    }
                }
            }
            Some(surface)
        })
    }

    fn create(width: i32, height: i32) -> Option<Self> {
        unsafe {
            let hdc = CreateCompatibleDC(HDC::default());
            if hdc.is_invalid() {
                return None;
            }
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    biHeight: -height,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
            let bitmap = match CreateDIBSection(
                hdc,
                &info,
                DIB_RGB_COLORS,
                &mut bits,
                windows::Win32::Foundation::HANDLE::default(),
                0,
            ) {
                Ok(bitmap) => bitmap,
                Err(_) => {
                    let _ = DeleteDC(hdc);
                    return None;
                }
            };
            let previous = SelectObject(hdc, HGDIOBJ(bitmap.0));
            Some(Self {
                hdc,
                bitmap,
                previous,
                bits: bits as *mut u8,
                width,
                height,
                font: None,
                font_key: (0, 0),
            })
        }
    }

    unsafe fn destroy(surface: &mut Self) {
        if let Some(font) = surface.font.take() {
            let _ = DeleteObject(HGDIOBJ(font.0));
        }
        let _ = SelectObject(surface.hdc, surface.previous);
        let _ = DeleteObject(HGDIOBJ(surface.bitmap.0));
        let _ = DeleteDC(surface.hdc);
        surface.hdc = HDC::default();
    }

    fn font(&mut self, style: TextStyle, scale: f32) -> Option<HFONT> {
        let height = -((style.height_px() * scale).round() as i32).max(1);
        let key = (style as u8, height);
        if self.font_key == key {
            return self.font;
        }
        unsafe {
            if let Some(old) = self.font.take() {
                let _ = DeleteObject(HGDIOBJ(old.0));
            }
            let face_name = to_wide(style.face());
            let font = CreateFontW(
                height,
                0,
                0,
                0,
                style.weight(),
                0,
                0,
                0,
                1, // DEFAULT_CHARSET
                0,
                0,
                5, // CLEARTYPE_NATURAL_QUALITY → 用 ANTIALIASED 更偏像素风
                0,
                PCWSTR(face_name.as_ptr()),
            );
            if font.is_invalid() {
                self.font_key = (0, 0);
                return None;
            }
            self.font = Some(font);
            self.font_key = key;
            Some(font)
        }
    }
}

thread_local! {
    /// thread_local 里的稳定地址，避免每次取用都重新分配
    static TEXT_SURFACE: std::cell::Cell<*mut TextSurface> = std::cell::Cell::new(
        Box::into_raw(Box::new(TextSurface {
            hdc: HDC::default(),
            bitmap: windows::Win32::Graphics::Gdi::HBITMAP::default(),
            previous: HGDIOBJ::default(),
            bits: std::ptr::null_mut(),
            width: 0,
            height: 0,
            font: None,
            font_key: (0, 0),
        })),
    );
}

fn to_wide(value: &str) -> Vec<u16> {
    value.encode_utf16().collect()
}

/// 一段文字的摆放与样式
struct TextSpec {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    style: TextStyle,
    rgba: [u8; 4],
    ellipsis: bool,
}

/// 把一行文字画进画布：光栅化到临时表面，再按灰度作为 alpha 合成
fn draw_text(canvas: &mut Canvas<'_>, value: &str, spec: TextSpec) {
    if value.is_empty() || spec.rgba[3] == 0 {
        return;
    }
    let style = spec.style;
    let rgba = spec.rgba;
    let scale = canvas.scale;
    let left = canvas.px(spec.x);
    let top = canvas.px(spec.y);
    let width = (canvas.px(spec.x + spec.w) - left).max(1);
    let height = (canvas.px(spec.y + spec.h) - top).max(1);

    let Some(surface) = TextSurface::ensure(width, height) else {
        return;
    };
    let Some(font) = surface.font(style, scale) else {
        return;
    };

    let mut wide = to_wide(value);
    // 目标宽度不够时按字符裁剪并补省略号
    if spec.ellipsis {
        let advance = measure(&surface.hdc, &wide, style, scale);
        if advance > width {
            let ell = to_wide("…");
            let ell_width = measure(&surface.hdc, &ell, style, scale);
            while !wide.is_empty() {
                wide.pop();
                let text_width = measure(&surface.hdc, &wide, style, scale);
                if text_width + ell_width <= width {
                    break;
                }
            }
            wide.extend(ell);
        }
    }

    let count = wide.len();
    if count == 0 {
        return;
    }

    // 清空并绘制：白字黑底，读回灰度即覆盖度
    unsafe {
        std::ptr::write_bytes(
            surface.bits,
            0,
            (surface.width * surface.height * 4) as usize,
        );
        let _ = SelectObject(surface.hdc, HGDIOBJ(font.0));
        let _ = SetBkMode(surface.hdc, TRANSPARENT);
        let _ = SetTextColor(surface.hdc, COLORREF(0x00ff_ffff));
        let extra = (style.spacing() * scale).round() as i32;
        let _ = SetTextCharacterExtra(surface.hdc, extra);

        let mut rect = RECT {
            left: 0,
            top: 0,
            // 必须用本次目标的宽高，而不是缓存表面的宽高：
            // 表面只会扩容，复用大表面时居中会按旧尺寸算，文字会跑位。
            right: width,
            bottom: height,
        };
        let mut flags = 0x0020 | 0x0004 | 0x0800; // SINGLELINE | VCENTER | NOPREFIX
        if style.centered() {
            flags |= 0x0001; // CENTER
        }
        let _ = DrawTextW(surface.hdc, &mut wide, &mut rect, DRAW_TEXT_FORMAT(flags));
    }

    // 合成：灰度 → alpha
    let stride = surface.width as usize * 4;
    for py in 0..height {
        let row = py as usize * stride;
        for px in 0..width {
            let offset = row + px as usize * 4;
            let coverage = unsafe { *surface.bits.add(offset + 2) }; // R 通道
            if coverage == 0 {
                continue;
            }
            let color = scale_alpha(rgba, coverage as f32 / 255.0);
            canvas.put(left + px, top + py, color);
        }
    }
}

/// 量一行文字的像素宽度（含已设置的字距）
fn measure(hdc: &HDC, text: &[u16], style: TextStyle, scale: f32) -> i32 {
    if text.is_empty() {
        return 0;
    }
    let extra = (style.spacing() * scale).round() as i32;
    let mut size = SIZE::default();
    unsafe {
        let _ = SetTextCharacterExtra(*hdc, extra);
        let _ = GetTextExtentPoint32W(*hdc, text, &mut size);
    }
    size.cx + extra * text.len() as i32
}

// ---------------------------------------------------------------------------
// 数值与颜色工具
// ---------------------------------------------------------------------------

/// 档内进度（0..1）：怒气值在当前档位区间里的相对位置。
/// 调用方（窗口层的重绘判定）也需要同一口径，所以对外公开。
pub fn tier_progress(anger: i32, tier: Tier) -> f32 {
    let index = match tier {
        Tier::Calm => 0,
        Tier::Irritated => 1,
        Tier::Angry => 2,
        Tier::Furious => 3,
        Tier::Nuclear => 4,
    };
    let lower = model::TIER_BOUNDS[index];
    let upper = if index == model::TIER_BOUNDS.len() - 1 {
        100
    } else {
        model::TIER_BOUNDS[index + 1]
    };
    let span = (upper - lower) as f32;
    if span <= 0.0 {
        return 0.0;
    }
    ((anger - lower) as f32 / span).clamp(0.0, 1.0)
}

fn slider_y(anger: i32) -> f32 {
    model::y_from_value(anger)
}

/// 两个颜色线性插值（含 alpha）
fn mix(from: [u8; 4], to: [u8; 4], t: f32) -> [u8; 4] {
    let t = t.clamp(0.0, 1.0);
    let channel = |a: u8, b: u8| -> u8 {
        let value = a as f32 + (b as f32 - a as f32) * t;
        value.round().clamp(0.0, 255.0) as u8
    };
    [
        channel(from[0], to[0]),
        channel(from[1], to[1]),
        channel(from[2], to[2]),
        channel(from[3], to[3]),
    ]
}

/// 半透明覆盖色压在不透明底色上
/// 标准 source-over：输入和输出都是非预乘 RGBA。
/// 不透明底色叠半透明条纹后仍应保持 alpha=255。
fn over(base: [u8; 4], overlay: [u8; 4]) -> [u8; 4] {
    let sa = overlay[3] as u32;
    let da = base[3] as u32;
    let out_a = sa + (da * (255 - sa) + 127) / 255;
    if out_a == 0 {
        return [0, 0, 0, 0];
    }
    let mut out = [0u8; 4];
    out[3] = out_a.min(255) as u8;
    for channel in 0..3 {
        let source = overlay[channel] as u32 * sa;
        let destination = (base[channel] as u32 * da * (255 - sa) + 127) / 255;
        let numerator = source + destination;
        out[channel] = ((numerator + out_a / 2) / out_a).min(255) as u8;
    }
    out
}

// ---------------------------------------------------------------------------
// 像素数字（5×7 点阵，3 倍缩放，右对齐）
// ---------------------------------------------------------------------------

const DIGIT_GLYPHS: [[u8; 7]; 10] = [
    [
        0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110,
    ],
    [
        0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
    ],
    [
        0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0b01000, 0b11111,
    ],
    [
        0b11111, 0b00010, 0b00100, 0b00010, 0b00001, 0b10001, 0b01110,
    ],
    [
        0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010,
    ],
    [
        0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110,
    ],
    [
        0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110,
    ],
    [
        0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000,
    ],
    [
        0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110,
    ],
    [
        0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100,
    ],
];

const DIGIT_SCALE: f32 = 3.0;
const DIGIT_W: f32 = 5.0 * DIGIT_SCALE;
#[cfg(test)]
const DIGIT_H: f32 = 7.0 * DIGIT_SCALE;
const DIGIT_GAP: f32 = 3.0;

fn pixel_number_cells(value: i32, right: f32, top: f32) -> Vec<(f32, f32, f32, f32)> {
    let text = model::clamp_anger(value as f64).to_string();
    let count = text.chars().count() as f32;
    let mut cursor = right - count * DIGIT_W - (count - 1.0) * DIGIT_GAP;
    let mut cells = Vec::new();
    for character in text.chars() {
        let Some(digit) = character.to_digit(10) else {
            cursor += DIGIT_W + DIGIT_GAP;
            continue;
        };
        let rows = &DIGIT_GLYPHS[digit as usize];
        for (row, bits) in rows.iter().enumerate() {
            for col in 0..5 {
                if bits & (1 << (4 - col)) == 0 {
                    continue;
                }
                cells.push((
                    cursor + col as f32 * DIGIT_SCALE,
                    top + row as f32 * DIGIT_SCALE,
                    DIGIT_SCALE,
                    DIGIT_SCALE,
                ));
            }
        }
        cursor += DIGIT_W + DIGIT_GAP;
    }
    cells
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blend_is_premultiplied_source_over() {
        let (w, h) = (4usize, 4usize);
        let mut pixels = vec![0u8; w * h * 4];
        let mut canvas = Canvas {
            pixels: &mut pixels,
            width: w,
            height: h,
            scale: 1.0,
        };
        // 不透明底色
        canvas.fill(0.0, 0.0, 4.0, 4.0, [0x10, 0x20, 0x30, 0xff]);
        // 半透明红压上去
        canvas.fill(0.0, 0.0, 1.0, 1.0, [0xff, 0x00, 0x00, 0x80]);
        let index = 0;
        // B,G,R,A：红 128/255 ≈ 50% 混合
        assert_eq!(pixels[index + 3], 0xff);
        assert!(pixels[index + 2] > 0x80, "红色通道应明显提高");
        assert!(
            pixels[index] > 0x10 && pixels[index] < 0x30,
            "蓝色介于两者之间"
        );
    }

    #[test]
    fn fill_clips_outside_buffer() {
        let (w, h) = (8usize, 8usize);
        let mut pixels = vec![0u8; w * h * 4];
        let mut canvas = Canvas {
            pixels: &mut pixels,
            width: w,
            height: h,
            scale: 1.0,
        };
        canvas.fill(-10.0, -10.0, 4.0, 4.0, [0xff, 0xff, 0xff, 0xff]);
        let opaque = pixels.chunks_exact(4).filter(|p| p[3] == 0xff).count();
        assert_eq!(opaque, 16, "只应填充左上 4×4");
    }

    #[test]
    fn scale_alpha_rounds_and_clamps() {
        assert_eq!(scale_alpha([1, 2, 3, 200], 0.5), [1, 2, 3, 100]);
        assert_eq!(scale_alpha([1, 2, 3, 200], 2.0), [1, 2, 3, 200]);
        assert_eq!(scale_alpha([1, 2, 3, 200], -1.0), [1, 2, 3, 0]);
    }

    #[test]
    fn pixel_digits_cover_zero_seven_and_hundred() {
        let zero = pixel_number_cells(0, DIGIT_RIGHT, DIGIT_TOP);
        assert_eq!(zero.len(), 19);
        assert_eq!(
            zero.iter().fold(f32::MAX, |acc, cell| acc.min(cell.0)),
            46.0
        );
        assert_eq!(
            zero.iter()
                .fold(f32::MIN, |acc, cell| acc.max(cell.0 + cell.2)),
            61.0
        );
        assert_eq!(
            zero.iter().fold(f32::MAX, |acc, cell| acc.min(cell.1)),
            224.0
        );

        let seven = pixel_number_cells(7, DIGIT_RIGHT, DIGIT_TOP);
        assert_eq!(seven.len(), 11);

        let hundred = pixel_number_cells(100, DIGIT_RIGHT, DIGIT_TOP);
        assert_eq!(hundred.len(), 48);
        for (x, y, w, h) in &hundred {
            assert!(*x >= DIGIT_RIGHT - 51.0 && x + w <= DIGIT_RIGHT);
            assert!(*y >= DIGIT_TOP && y + h <= DIGIT_TOP + DIGIT_H);
        }
        assert_eq!(pixel_number_cells(180, DIGIT_RIGHT, DIGIT_TOP).len(), 48);
        assert_eq!(pixel_number_cells(-5, DIGIT_RIGHT, DIGIT_TOP).len(), 19);
    }

    #[test]
    fn slider_y_and_anger_are_inverse() {
        assert_eq!(slider_y(0), FILL_BOTTOM);
        assert_eq!(slider_y(100), FILL_TOP);
        for value in 0..=100 {
            let y = slider_y(value);
            assert!((FILL_TOP..=FILL_BOTTOM).contains(&y));
            assert_eq!(model::value_from_y(y), value);
        }
    }

    #[test]
    fn colour_table_matches_stylesheet() {
        assert_eq!(BG_DEEP, [0x0b, 0x0b, 0x0b, 0xff]);
        assert_eq!(BG_PANEL, [0x15, 0x15, 0x15, 0xff]);
        assert_eq!(METAL_1, [0x2a, 0x2a, 0x2a, 0xff]);
        assert_eq!(METAL_2, [0x3a, 0x3a, 0x3a, 0xff]);
        assert_eq!(METAL_HI, [0x5a, 0x5a, 0x5a, 0xff]);
        assert_eq!(BONE, [0xd8, 0xcf, 0xb8, 0xff]);
        assert_eq!(BONE_DIM, [0x9b, 0x94, 0x83, 0xff]);
        assert_eq!(BLOOD, [0xb3, 0x12, 0x1b, 0xff]);
        assert_eq!(BLOOD_HI, [0xe0, 0x3a, 0x2f, 0xff]);
        assert_eq!(AMBER, [0xd9, 0xa4, 0x41, 0xff]);
        assert_eq!(FOCUS, [0xf2, 0xe6, 0xc9, 0xff]);
        assert_eq!(TRACK_BG, [0x1a, 0x1a, 0x1a, 0xff]);
        assert_eq!(BAR_BG, [0x0b, 0x0b, 0x0b, 0xf0]);
        assert_eq!(TOAST_BG, [0x0b, 0x0b, 0x0b, 0xf5]);
        assert_eq!(THUMB_HALO, [0xe0, 0x3a, 0x2f, 0x33]);

        assert_eq!(mix(BLOOD, METAL_HI, 0.0), BLOOD);
        assert_eq!(mix(BLOOD, METAL_HI, 1.0), METAL_HI);
        assert_eq!(over(BONE, FILL_STRIPE), [0x77, 0x72, 0x65, 0xff]);
        assert_eq!(over(BONE, [0xff, 0xff, 0xff, 0x00]), BONE);

        assert_eq!(normalise_scale(f32::NAN), 1.0);
        assert_eq!(normalise_scale(0.0), 1.0);
        assert_eq!(normalise_scale(1.25), 1.25);
        assert_eq!(normalise_scale(9.0), 4.0);
    }

    /// 静止画面的默认视图：动效全部结束、底栏收起
    fn view(anger: i32, tier: Tier) -> ViewModel<'static> {
        let grid: &'static [u8; face::GRID_LEN] =
            Box::leak(Box::new(face::render(tier, 1234, false)));
        ViewModel {
            anger,
            tier,
            hover_progress: 0.0,
            grip_hover: false,
            dragging: false,
            hover_zero: false,
            thumb_hover: false,
            focused: false,
            grid,
            toast: None,
            toast_error: false,
            scale: 1.0,
            reduced_motion: false,
            hit: 1.0,
            tier_flash: 1.0,
            burst: 1.0,
            relax: 1.0,
            settle: 1.0,
            bounce: 1.0,
            dissolve: 1.0,
            prev_grid: None,
        }
    }

    fn render_view(view: &ViewModel<'_>) -> Vec<u8> {
        let (w, h) = (VIEW_W as usize, VIEW_H as usize);
        let mut pixels = vec![0u8; w * h * 4];
        render(&mut pixels, w, h, view, &mut Background::new()).expect("render 应成功");
        pixels
    }

    /// 取逻辑坐标处的像素（BGRA）
    fn pixel(pixels: &[u8], x: f32, y: f32) -> [u8; 4] {
        let index = (y as usize * VIEW_W as usize + x as usize) * 4;
        [
            pixels[index],
            pixels[index + 1],
            pixels[index + 2],
            pixels[index + 3],
        ]
    }

    #[test]
    fn render_produces_pixels_for_every_tier() {
        for (tier, anger) in [
            (Tier::Calm, 0),
            (Tier::Irritated, 25),
            (Tier::Angry, 45),
            (Tier::Furious, 70),
            (Tier::Nuclear, 95),
        ] {
            let pixels = render_view(&view(anger, tier));
            let opaque = pixels.chunks_exact(4).filter(|p| p[3] > 200).count();
            assert!(opaque > 40_000, "{tier:?} 应铺满面板，实际 {opaque}");
            // 面板四角外应保持透明（分层窗口的圆角/留白）
            assert_eq!(pixels[3], 0, "左上角应透明");
        }
    }

    #[test]
    fn render_rejects_invalid_buffer() {
        let mut small = vec![0u8; 16];
        assert!(render(&mut small, 10, 10, &view(0, Tier::Calm), &mut Background::new()).is_err());
    }

    #[test]
    fn face_sits_inside_the_screen() {
        let pixels = render_view(&view(0, Tier::Calm));
        // 屏内左上角是屏底色，不是面板色
        let corner = pixel(&pixels, SCREEN_X + 2.0, SCREEN_Y + 2.0);
        assert_eq!(corner[3], 0xff);
        assert!(
            corner[0] < 0x20 && corner[1] < 0x20 && corner[2] < 0x20,
            "屏底应接近纯黑"
        );
        // 屏幕边框：屏外 1px 是斜面，屏内是屏底
        let bevel = pixel(&pixels, SCREEN_X - 1.0, SCREEN_Y + 4.0);
        assert_eq!(bevel[3], 0xff, "屏幕斜面应不透明");
    }

    #[test]
    fn slider_segments_break_the_fill() {
        let pixels = render_view(&view(100, Tier::Nuclear));
        for bound in [20, 40, 60, 80] {
            let row = slider_y(bound).round();
            let gap = pixel(&pixels, TRACK_X + 3.0, row);
            assert_eq!(gap, [0, 0, 0, 0xff], "档位 {bound} 处应是 1px 分段缝");
        }
    }

    #[test]
    fn tier_ticks_use_tier_accent() {
        let pixels = render_view(&view(100, Tier::Nuclear));
        let accent = face::accent(Tier::Nuclear);
        let tick = pixel(&pixels, TICK_X + 3.0, slider_y(80).round());
        assert_eq!([tick[2], tick[1], tick[0], tick[3]], accent, "80 刻线应取核爆档强调色");
    }

    #[test]
    fn hover_bar_fades_in_with_progress() {
        let mut hidden = view(85, Tier::Nuclear);
        hidden.hover_progress = 0.0;
        let mut shown = view(85, Tier::Nuclear);
        shown.hover_progress = 1.0;
        let hidden_pixels = render_view(&hidden);
        let shown_pixels = render_view(&shown);
        let probe = (BAR_Y + 20.0) as usize * VIEW_W as usize * 4 + (BAR_X + 20.0) as usize * 4;
        assert_ne!(
            &hidden_pixels[probe..probe + 4],
            &shown_pixels[probe..probe + 4],
            "底栏展开后应覆盖面板"
        );
        // 收起时底栏区域仍是面板底色
        assert_eq!(pixel(&hidden_pixels, BAR_X + 20.0, BAR_Y + 20.0)[3], 0xff);
    }

    #[test]
    fn reduced_motion_drops_scanlines_and_pulses() {
        let mut calm = view(0, Tier::Calm);
        let mut reduced = view(0, Tier::Calm);
        reduced.reduced_motion = true;
        let full = render_view(&calm);
        let quiet = render_view(&reduced);
        assert_ne!(full, quiet, "关闭动效后应去掉扫描线");

        // 跨档脉冲在减少动态效果下不出现
        calm.tier_flash = 0.0;
        reduced.tier_flash = 0.0;
        assert!(render_view(&calm) != render_view(&reduced));
    }

    #[test]
    fn dissolve_mixes_previous_and_current_grid() {
        let prev = face::render(Tier::Calm, 0, false);
        let mut start = view(85, Tier::Nuclear);
        start.dissolve = 0.0;
        start.prev_grid = Some(&prev);
        let mut done = view(85, Tier::Nuclear);
        done.dissolve = 1.0;
        done.prev_grid = Some(&prev);
        let mixed = render_view(&start);
        let final_frame = render_view(&done);
        assert_ne!(mixed, final_frame, "溶解起点应保留上一档的脸");
    }

    #[test]
    fn cell_threshold_is_stable_and_spread() {
        assert_eq!(cell_threshold(3, 7), cell_threshold(3, 7));
        let mut low = 0;
        let mut high = 0;
        for row in 0..face::SIZE {
            for col in 0..face::SIZE {
                let value = cell_threshold(row, col);
                assert!((0.0..1.0).contains(&value));
                if value < 0.5 {
                    low += 1;
                } else {
                    high += 1;
                }
            }
        }
        assert!(low > 300 && high > 300, "阈值应大致均匀分布：{low}/{high}");
    }
}
