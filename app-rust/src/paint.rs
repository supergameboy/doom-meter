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
pub struct ViewModel<'a> {
    pub anger: i32,
    pub tier: Tier,
    pub hover: bool,
    pub dragging: bool,
    pub hover_zero: bool,
    pub thumb_hover: bool,
    pub focused: bool,
    pub time_ms: u64,
    pub blink: bool,
    pub toast: Option<&'a str>,
    pub toast_error: bool,
    pub scale: f32,
}

const VIEW_W: f32 = 180.0;
const VIEW_H: f32 = 260.0;

const PANEL_IN: f32 = 4.0;
const PANEL_RIGHT: f32 = 176.0;
const PANEL_BOTTOM: f32 = 256.0;

const GRIP_TOP: f32 = 4.0;
const GRIP_BOTTOM: f32 = 28.0;

const FACE_X: f32 = 16.0;
const FACE_Y: f32 = 32.0;
const FACE_SIZE: f32 = 128.0;
const FACE_CELL: f32 = 4.0;
const FACE_SHADE_H: f32 = 16.0;

const GLOW_CX: f32 = 68.0;
const GLOW_CY: f32 = 92.0;
const GLOW_R: f32 = 80.0;
/// CSS radial-gradient 的透明停止点在 70%
const GLOW_STOP: f32 = 0.7;

const TRACK_X: f32 = 162.0;
const TRACK_W: f32 = 4.0;
const TRACK_TOP: f32 = 32.0;
const TRACK_BOTTOM: f32 = 208.0;

#[cfg(test)]
const FILL_TOP: f32 = 36.0;
const FILL_BOTTOM: f32 = 204.0;

const THUMB_CX: f32 = 164.0;
const TICK_X: f32 = 168.0;

const BAR_X: f32 = 4.0;
const BAR_Y: f32 = 214.0;
const BAR_W: f32 = 172.0;
const BAR_H: f32 = 42.0;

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
const THUMB_HALO: [u8; 4] = [0xe0, 0x3a, 0x2f, 0x33];
const SCANLINE: [u8; 4] = [0x00, 0x00, 0x00, 0x17];
const GRID_LINE: [u8; 4] = [0xff, 0xff, 0xff, 0x03];
const FILL_STRIPE: [u8; 4] = [0x00, 0x00, 0x00, 0x73];
const BAR_BG: [u8; 4] = [0x0b, 0x0b, 0x0b, 0xf0];
const TOAST_BG: [u8; 4] = [0x0b, 0x0b, 0x0b, 0xf5];

/// 文字样式：字号（逻辑 px）、字重、字体族
#[derive(Clone, Copy, PartialEq, Eq)]
enum TextStyle {
    /// 顶部标题：Consolas 8px 600，字距 1px，居中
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
            TextStyle::Title => 8.0,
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
            TextStyle::Title => 1.0,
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
}

impl Background {
    pub fn new() -> Self {
        Self {
            pixels: Vec::new(),
            width: 0,
            height: 0,
            tier: Tier::Calm,
            scale: 0.0,
        }
    }

    /// 取到背景像素；尺寸、档位或缩放变化时重建。
    pub fn pixels(&mut self, width: usize, height: usize, tier: Tier, scale: f32) -> &[u8] {
        let scale = normalise_scale(scale);
        let rebuild = self.width != width
            || self.height != height
            || self.tier != tier
            || (self.scale - scale).abs() > f32::EPSILON;
        if rebuild {
            self.pixels.resize(width * height * 4, 0);
            let mut canvas = Canvas {
                pixels: &mut self.pixels,
                width,
                height,
                scale,
            };
            canvas.clear();
            draw_panel(&mut canvas);
            draw_grip(&mut canvas);
            draw_glow(&mut canvas, tier);
            self.width = width;
            self.height = height;
            self.tier = tier;
            self.scale = scale;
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
    let backdrop = background.pixels(width, height, view.tier, scale);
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

    /// 径向辉光：中心不透明，到 `GLOW_STOP × 半径` 处完全透明
    fn radial_glow(&mut self, cx: f32, cy: f32, radius: f32, rgba: [u8; 4]) {
        if rgba[3] == 0 {
            return;
        }
        let inner = radius * GLOW_STOP;
        let ax = self.px(cx - radius).max(0);
        let ay = self.px(cy - radius).max(0);
        let bx = self.px(cx + radius).min(self.width as i32);
        let by = self.px(cy + radius).min(self.height as i32);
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
    draw_face(canvas, view, anger);
    draw_slider(canvas, view, anger);
    if view.hover {
        draw_bar(canvas, view, anger);
    }
    if let Some(toast) = view.toast {
        draw_toast(canvas, toast, view.toast_error);
    }
    draw_corner_rivets(canvas);
}

/// 档位辉光：属于背景层，只在换档时重画
fn draw_glow(canvas: &mut Canvas<'_>, tier: Tier) {
    let accent = face::accent(tier);
    let glow_alpha = face::glow_alpha(tier);
    if glow_alpha > 0.001 {
        canvas.radial_glow(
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
}

/// 1. 面板：2px 立体边框 + 底色 + 1px 内描边 + 网格 / 扫描线
fn draw_panel(canvas: &mut Canvas<'_>) {
    canvas.fill(2.0, 2.0, VIEW_W - 2.0, PANEL_IN, METAL_HI);
    canvas.fill(2.0, 2.0, PANEL_IN, VIEW_H - 2.0, METAL_HI);
    canvas.fill(2.0, VIEW_H - PANEL_IN, VIEW_W - 2.0, VIEW_H - 2.0, BG_DEEP);
    canvas.fill(VIEW_W - PANEL_IN, 2.0, VIEW_W - 2.0, VIEW_H - 2.0, BG_DEEP);
    canvas.fill(PANEL_IN, PANEL_IN, PANEL_RIGHT, PANEL_BOTTOM, BG_PANEL);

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
    let mut y = PANEL_IN;
    while y < PANEL_BOTTOM {
        canvas.fill(PANEL_IN + 1.0, y, PANEL_RIGHT - 1.0, y + 1.0, SCANLINE);
        y += 3.0;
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
        rivet(canvas, PANEL_IN + offset, GRIP_TOP + 10.0, RIVET);
    }
    draw_text(
        canvas,
        "DOOM METER",
        PANEL_IN,
        GRIP_TOP,
        PANEL_RIGHT - PANEL_IN,
        GRIP_BOTTOM - GRIP_TOP,
        TextStyle::Title,
        BONE_DIM,
        false,
    );
}

/// 3. 脸区：像素网格 → 内描边 → 顶部渐隐（辉光在背景层）
fn draw_face(canvas: &mut Canvas<'_>, view: &ViewModel<'_>, anger: i32) {
    let grid = face::render_with_progress(
        view.tier,
        view.time_ms,
        view.blink,
        tier_progress(anger, view.tier),
    );
    // 每个 4px 格子一次填充，同色游程合并
    for row in 0..face::SIZE {
        let y0 = FACE_Y + row as f32 * FACE_CELL;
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
            canvas.fill(
                FACE_X + start as f32 * FACE_CELL,
                y0,
                FACE_X + col as f32 * FACE_CELL,
                y0 + FACE_CELL,
                color,
            );
        }
    }

    canvas.fill(FACE_X, FACE_Y, FACE_X + FACE_SIZE, FACE_Y + 1.0, INK);
    canvas.fill(FACE_X, FACE_Y, FACE_X + 1.0, FACE_Y + FACE_SIZE, INK);
    canvas.fill(
        FACE_X,
        FACE_Y + FACE_SIZE - 1.0,
        FACE_X + FACE_SIZE,
        FACE_Y + FACE_SIZE,
        INK,
    );
    canvas.fill(
        FACE_X + FACE_SIZE - 1.0,
        FACE_Y,
        FACE_X + FACE_SIZE,
        FACE_Y + FACE_SIZE,
        INK,
    );

    let mut row = 0.0f32;
    while row < FACE_SHADE_H {
        let falloff = 1.0 - row / FACE_SHADE_H;
        canvas.fill_alpha(
            FACE_X,
            FACE_Y + row,
            FACE_X + FACE_SIZE,
            FACE_Y + row + 1.0,
            [0, 0, 0, 0xff],
            0.65 * falloff * falloff,
        );
        row += 1.0;
    }
}

/// 4. 滑条：轨道 → 渐变填充 → 刻度 → 滑块
fn draw_slider(canvas: &mut Canvas<'_>, view: &ViewModel<'_>, anger: i32) {
    let accent = face::accent(view.tier);

    canvas.fill(TRACK_X, TRACK_TOP, TRACK_X + TRACK_W, TRACK_BOTTOM, INK);
    canvas.fill(
        TRACK_X + 1.0,
        TRACK_TOP + 1.0,
        TRACK_X + TRACK_W - 1.0,
        TRACK_BOTTOM - 1.0,
        TRACK_BG,
    );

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
            canvas.fill(TRACK_X, y, TRACK_X + TRACK_W, y + 1.0, color);
            y += 1.0;
        }
    }

    for value in (0..=100).step_by(10) {
        canvas.fill(
            TICK_X,
            slider_y(value),
            TICK_X + 2.0,
            slider_y(value) + 1.0,
            METAL_HI,
        );
    }

    draw_thumb(canvas, view, anger);
}

/// 5. 滑块：默认 12×8，悬停 14×10 + 光晕，拖动中 11×7，focus 加外框
fn draw_thumb(canvas: &mut Canvas<'_>, view: &ViewModel<'_>, anger: i32) {
    let center_y = slider_y(anger);
    let (width, height) = if view.dragging {
        (11.0, 7.0)
    } else if view.thumb_hover || view.focused {
        (14.0, 10.0)
    } else {
        (12.0, 8.0)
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
    canvas.fill(left + 1.0, top + 3.0, right - 1.0, top + 4.0, BLOOD);

    if view.focused {
        canvas.fill(left - 4.0, top - 4.0, right + 4.0, top - 2.0, FOCUS);
        canvas.fill(left - 4.0, bottom + 2.0, right + 4.0, bottom + 4.0, FOCUS);
        canvas.fill(left - 4.0, top - 4.0, left - 2.0, bottom + 4.0, FOCUS);
        canvas.fill(right + 2.0, top - 4.0, right + 4.0, bottom + 4.0, FOCUS);
    }
}

/// 6. 底栏：像素数字 + 档位色条 + 档位文字 + 归零按钮
fn draw_bar(canvas: &mut Canvas<'_>, view: &ViewModel<'_>, anger: i32) {
    let accent = face::accent(view.tier);
    canvas.fill(BAR_X, BAR_Y, BAR_X + BAR_W, BAR_Y + BAR_H, BAR_BG);
    canvas.fill(BAR_X, BAR_Y, BAR_X + BAR_W, BAR_Y + 2.0, accent);

    for (x, y, w, h) in pixel_number_cells(anger, DIGIT_RIGHT, DIGIT_TOP) {
        canvas.fill(x, y, x + w, y + h, BONE);
    }

    canvas.fill(
        BAR_X + 60.0,
        BAR_Y + 16.0,
        BAR_X + 62.0,
        BAR_Y + 26.0,
        accent,
    );
    draw_text(
        canvas,
        view.tier.label(),
        BAR_X + 66.0,
        BAR_Y,
        54.0,
        BAR_H,
        TextStyle::Label,
        BONE,
        false,
    );

    let (left, top) = (124.0, 9.0);
    let (right, bottom) = (left + 40.0, top + 24.0);
    let background = if view.hover_zero { METAL_2 } else { METAL_1 };
    canvas.fill(
        BAR_X + left,
        BAR_Y + top,
        BAR_X + right,
        BAR_Y + bottom,
        background,
    );
    canvas.fill(
        BAR_X + left,
        BAR_Y + top,
        BAR_X + right,
        BAR_Y + top + 1.0,
        METAL_HI,
    );
    canvas.fill(
        BAR_X + left,
        BAR_Y + top,
        BAR_X + left + 1.0,
        BAR_Y + bottom,
        METAL_HI,
    );
    canvas.fill(
        BAR_X + left,
        BAR_Y + bottom - 1.0,
        BAR_X + right,
        BAR_Y + bottom,
        INK,
    );
    canvas.fill(
        BAR_X + right - 1.0,
        BAR_Y + top,
        BAR_X + right,
        BAR_Y + bottom,
        INK,
    );

    let label_color = if anger == 0 { BONE_DIM } else { BONE };
    draw_text(
        canvas,
        "归零",
        BAR_X + left,
        BAR_Y + top,
        40.0,
        24.0,
        TextStyle::Button,
        label_color,
        false,
    );
}

/// 7. toast：盖在底栏位置，左侧 3px 竖条 + 12px 文字
fn draw_toast(canvas: &mut Canvas<'_>, toast: &str, error: bool) {
    let accent = if error { BLOOD_HI } else { AMBER };
    canvas.fill(BAR_X, BAR_Y, BAR_X + BAR_W, BAR_Y + BAR_H, TOAST_BG);
    canvas.fill(BAR_X, BAR_Y, BAR_X + 3.0, BAR_Y + BAR_H, accent);
    draw_text(
        canvas,
        toast,
        BAR_X + 11.0,
        BAR_Y,
        BAR_W - 11.0 - 8.0,
        BAR_H,
        TextStyle::Toast,
        BONE,
        true,
    );
}

/// 8. 四角铆钉
fn draw_corner_rivets(canvas: &mut Canvas<'_>) {
    for (x, y) in [(6.0, 6.0), (170.0, 6.0), (6.0, 250.0), (170.0, 250.0)] {
        rivet(canvas, x, y, RIVET);
    }
}

/// 4×4 圆点铆钉
fn rivet(canvas: &mut Canvas<'_>, x: f32, y: f32, rgba: [u8; 4]) {
    canvas.fill(x, y + 1.0, x + 4.0, y + 3.0, rgba);
    canvas.fill(x + 1.0, y, x + 3.0, y + 4.0, rgba);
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

/// 把一行文字画进画布：光栅化到临时表面，再按灰度作为 alpha 合成
fn draw_text(
    canvas: &mut Canvas<'_>,
    value: &str,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    style: TextStyle,
    rgba: [u8; 4],
    ellipsis: bool,
) {
    if value.is_empty() || rgba[3] == 0 {
        return;
    }
    let scale = canvas.scale;
    let left = canvas.px(x);
    let top = canvas.px(y);
    let width = (canvas.px(x + w) - left).max(1);
    let height = (canvas.px(y + h) - top).max(1);

    let Some(surface) = TextSurface::ensure(width, height) else {
        return;
    };
    let Some(font) = surface.font(style, scale) else {
        return;
    };

    let mut wide = to_wide(value);
    // 目标宽度不够时按字符裁剪并补省略号
    if ellipsis {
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

    #[test]
    fn render_produces_pixels_for_every_tier() {
        for (tier, anger) in [
            (Tier::Calm, 0),
            (Tier::Irritated, 25),
            (Tier::Angry, 45),
            (Tier::Furious, 70),
            (Tier::Nuclear, 95),
        ] {
            let (w, h) = (VIEW_W as usize, VIEW_H as usize);
            let mut pixels = vec![0u8; w * h * 4];
            let view = ViewModel {
                anger,
                tier,
                hover: true,
                dragging: false,
                hover_zero: false,
                thumb_hover: false,
                focused: false,
                time_ms: 1234,
                blink: false,
                toast: None,
                toast_error: false,
                scale: 1.0,
            };
            render(&mut pixels, w, h, &view, &mut Background::new()).expect("render 应成功");
            let opaque = pixels.chunks_exact(4).filter(|p| p[3] > 200).count();
            assert!(opaque > 40_000, "{tier:?} 应铺满面板，实际 {opaque}");
            // 面板四角外应保持透明（分层窗口的圆角/留白）
            assert_eq!(pixels[3], 0, "左上角应透明");
        }
    }

    #[test]
    fn render_rejects_invalid_buffer() {
        let view = ViewModel {
            anger: 0,
            tier: Tier::Calm,
            hover: false,
            dragging: false,
            hover_zero: false,
            thumb_hover: false,
            focused: false,
            time_ms: 0,
            blink: false,
            toast: None,
            toast_error: false,
            scale: 1.0,
        };
        let mut small = vec![0u8; 16];
        assert!(render(&mut small, 10, 10, &view, &mut Background::new()).is_err());
    }
}
