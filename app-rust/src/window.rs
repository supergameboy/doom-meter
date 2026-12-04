//! 原生 Win32 挂件窗口：分层窗口、Direct2D 绘制、鼠标/键盘输入、托盘与快捷键。

use std::cell::RefCell;
use std::ffi::c_void;
use std::time::{Duration, Instant};

use doom_meter::model::{self, ChangeSource, Config, DecayMode, MoodSnapshot};
use doom_meter::paint::{self, ViewModel};
use doom_meter::state::MoodStore;
use doom_meter::{config, log, pending};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{
    COLORREF, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, EndPaint, GetDC,
    GetMonitorInfoW, InvalidateRect, MonitorFromRect, ReleaseDC, SelectObject, AC_SRC_ALPHA,
    AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS, HDC, HGDIOBJ,
    MONITORINFO, MONITOR_DEFAULTTONEAREST, PAINTSTRUCT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::{
    GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_DOWN,
    VK_END, VK_HOME, VK_LEFT, VK_RIGHT, VK_SHIFT, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::hotkey;
use crate::tray::{self, Tray};

const CLASS_NAME: PCWSTR = w!("DoomMeterRust");
const TIMER_ID: usize = 1;
const WINDOW_TITLE: PCWSTR = w!("用户彻底怒了");

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Zone {
    Outside,
    Panel,
    Grip,
    Face,
    Slider,
    Zero,
}

struct Dib {
    hdc: HDC,
    bitmap: windows::Win32::Graphics::Gdi::HBITMAP,
    previous: HGDIOBJ,
    bits: *mut u8,
    width: i32,
    height: i32,
}

impl Dib {
    fn new(width: i32, height: i32) -> Result<Self, String> {
        unsafe {
            let screen = GetDC(HWND::default());
            let hdc = CreateCompatibleDC(screen);
            let _ = ReleaseDC(HWND::default(), screen);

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
            let mut bits: *mut c_void = std::ptr::null_mut();
            let bitmap =
                CreateDIBSection(hdc, &info, DIB_RGB_COLORS, &mut bits, HANDLE::default(), 0)
                    .map_err(|error| error.message())?;
            let previous = SelectObject(hdc, HGDIOBJ(bitmap.0));
            Ok(Self {
                hdc,
                bitmap,
                previous,
                bits: bits as *mut u8,
                width,
                height,
            })
        }
    }

    fn clear(&self) {
        unsafe {
            std::ptr::write_bytes(self.bits, 0, (self.width * self.height * 4) as usize);
        }
    }

    fn buffer(&mut self) -> &mut [u8] {
        unsafe {
            std::slice::from_raw_parts_mut(self.bits, (self.width * self.height * 4) as usize)
        }
    }
}

impl Drop for Dib {
    fn drop(&mut self) {
        unsafe {
            let _ = SelectObject(self.hdc, self.previous);
            let _ = DeleteObject(HGDIOBJ(self.bitmap.0));
            let _ = DeleteDC(self.hdc);
        }
    }
}

struct Toast {
    text: String,
    error: bool,
    until: Instant,
}

struct App {
    hwnd: HWND,
    store: MoodStore,
    config: Config,
    tray: Option<Tray>,
    dib: Option<Dib>,
    background: paint::Background,
    scale: f32,
    zone: Zone,
    hover_window: bool,
    dragging_slider: bool,
    dragging_window: bool,
    drag_offset: POINT,
    focused: bool,
    blink: bool,
    next_blink_at: Instant,
    blink_until: Option<Instant>,
    toast: Option<Toast>,
    pin_until: Option<Instant>,
    last_heartbeat: Instant,
    next_decay_at: Instant,
    last_persist: Instant,
    first_frame: bool,
    last_frame_hash: u64,
    last_scene_key: u64,
    settings_was_open: bool,
    hotkey_ok: bool,
    visible: bool,
    rng: u64,
    last_tray_tip: String,
}

impl App {
    fn snapshot(&self) -> MoodSnapshot {
        self.store.snapshot()
    }

    fn hover_bar_visible(&self) -> bool {
        self.hover_window
            || self
                .pin_until
                .map(|at| Instant::now() < at)
                .unwrap_or(false)
    }

    fn pin(&mut self) {
        self.pin_until = Some(Instant::now() + Duration::from_millis(1500));
    }

    fn show_toast(&mut self, text: &str, error: bool) {
        self.toast = Some(Toast {
            text: text.to_string(),
            error,
            until: Instant::now() + Duration::from_millis(if error { 2500 } else { 1200 }),
        });
    }

    fn persist(&mut self) {
        let state = self.store.state();
        if let Err(error) = config::write_state(&state) {
            log::log_event("STATE_WRITE_FAILED", &error);
            self.show_toast("状态写入失败", true);
        }
        for event in self.store.take_user_events() {
            if let Err(error) = pending::push_user_event(&event) {
                log::log_event("PENDING_WRITE_FAILED", &error);
            }
        }
    }

    fn save_position(&mut self) {
        let mut rect = windows::Win32::Foundation::RECT::default();
        unsafe {
            let _ = GetWindowRect(self.hwnd, &mut rect);
        }
        self.config.window_x = Some(rect.left);
        self.config.window_y = Some(rect.top);
        if let Err(error) = config::save_config(&self.config) {
            log::log_event("CONFIG_WRITE_FAILED", &error);
        }
    }

    fn invalidate(&self) {
        unsafe {
            let _ = InvalidateRect(self.hwnd, None, false);
        }
    }

    fn window_size(&self) -> (i32, i32) {
        (
            (model::WINDOW_WIDTH as f32 * self.scale).round() as i32,
            (model::WINDOW_HEIGHT as f32 * self.scale).round() as i32,
        )
    }

    fn render(&mut self) {
        let now_ms = self.started_at().elapsed().as_millis() as u64;
        self.render_at(now_ms);
    }

    fn render_at(&mut self, time_ms: u64) {
        let (width, height) = self.window_size();
        let need_new = match &self.dib {
            Some(dib) => dib.width != width || dib.height != height,
            None => true,
        };
        if need_new {
            match Dib::new(width, height) {
                Ok(dib) => self.dib = Some(dib),
                Err(error) => {
                    log::log_event("WINDOW_CREATE_FAILED", &error);
                    return;
                }
            }
        }
        let anger = self.store.anger();
        let tier = self.store.tier();
        let toast_text = self
            .toast
            .as_ref()
            .filter(|toast| Instant::now() < toast.until)
            .map(|toast| toast.text.clone());
        let toast_error = self
            .toast
            .as_ref()
            .filter(|toast| Instant::now() < toast.until)
            .map(|toast| toast.error)
            .unwrap_or(false);
        let scale = self.scale;
        let view = ViewModel {
            anger,
            tier,
            hover: self.hover_bar_visible() && toast_text.is_none(),
            dragging: self.dragging_slider,
            hover_zero: self.zone == Zone::Zero,
            thumb_hover: self.zone == Zone::Slider,
            focused: self.focused,
            time_ms,
            blink: self.blink,
            toast: toast_text.as_deref(),
            toast_error,
            scale,
        };

        let Some(dib) = self.dib.as_mut() else {
            return;
        };
        dib.clear();
        let dib_width = dib.width as usize;
        let dib_height = dib.height as usize;
        if let Err(error) = paint::render(
            dib.buffer(),
            dib_width,
            dib_height,
            &view,
            &mut self.background,
        ) {
            log::log_event("PAINT_FAILED", &error);
            return;
        }
        if self.first_frame {
            self.first_frame = false;
            boot_trace("首帧绘制完成");
        }

        // 画面没有变化时跳过 UpdateLayeredWindow（呼吸/眨眼静止时大多数帧相同）
        let hash = frame_hash(dib.buffer());
        if hash == self.last_frame_hash {
            return;
        }
        self.last_frame_hash = hash;
        unsafe {
            let mut rect = windows::Win32::Foundation::RECT::default();
            if GetWindowRect(self.hwnd, &mut rect).is_err() {
                return;
            }
            let screen = GetDC(HWND::default());
            let dst = POINT {
                x: rect.left,
                y: rect.top,
            };
            let size = SIZE {
                cx: width,
                cy: height,
            };
            let src = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let _ = UpdateLayeredWindow(
                self.hwnd,
                screen,
                Some(&dst),
                Some(&size),
                dib.hdc,
                Some(&src),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
            let _ = ReleaseDC(HWND::default(), screen);
        }
    }

    fn started_at(&self) -> Instant {
        STARTED.with(|cell| *cell)
    }

    fn tick(&mut self) {
        let now = Instant::now();

        if let Some(deadline) = self.store.step_merge_deadline() {
            if now >= deadline {
                self.store.flush_step();
                self.persist();
            }
        }

        if self.blink_until.map(|until| now >= until).unwrap_or(false) {
            self.blink = false;
            self.blink_until = None;
        }
        if now >= self.next_blink_at {
            let params = doom_meter::face::params(self.store.tier());
            if params.blink {
                self.blink = true;
                self.blink_until = Some(now + Duration::from_millis(params.blink_ms as u64));
                let span = params
                    .blink_max_ms
                    .saturating_sub(params.blink_min_ms)
                    .max(1);
                self.rng = self.rng.wrapping_mul(6364136223846793005).wrapping_add(1);
                let delay = params.blink_min_ms as u64 + self.rng % span as u64;
                self.next_blink_at = now + Duration::from_millis(delay);
            } else {
                self.next_blink_at = now + Duration::from_secs(3600);
            }
        }

        if now.duration_since(self.last_heartbeat)
            >= Duration::from_millis(model::HEARTBEAT_INTERVAL_MS)
        {
            self.last_heartbeat = now;
            if let Err(error) = config::write_heartbeat(true) {
                log::log_event("HEARTBEAT_WRITE_FAILED", &error);
            }
        }

        if now >= self.next_decay_at {
            let mode = self.config.decay_mode;
            if let Some(snapshot) = self.store.apply_decay(mode) {
                self.persist();
                self.update_tray_tip(&snapshot);
            }
            self.next_decay_at = now
                + Duration::from_millis(if mode == DecayMode::Step {
                    model::DECAY_STEP_INTERVAL_MS
                } else {
                    model::DECAY_TICK_MS
                });
        }

        if self
            .toast
            .as_ref()
            .map(|toast| now >= toast.until)
            .unwrap_or(false)
        {
            self.toast = None;
        }

        if self.visible {
            let now_ms = self.started_at().elapsed().as_millis() as u64;
            let key = self.scene_key(now_ms);
            if key != self.last_scene_key {
                self.last_scene_key = key;
                self.render_at(now_ms);
            }
        }
        self.sync_settings();
    }

    /// 设置窗口关闭后：把可能已更新的 hotkey 同步回主配置。
    /// 设置模块在保存时已经写盘并注册了新热键，这里只更新内存副本。
    fn sync_settings(&mut self) {
        if self.settings_was_open && !crate::settings::is_open() {
            let config = config::load_config();
            // 设置窗口可能在捕获期间注销了旧热键，这里统一重新注册
            hotkey::unregister(self.hwnd);
            self.hotkey_ok = hotkey::register(self.hwnd, &config.hotkey).is_ok();
            self.config = config;
        }
        self.settings_was_open = crate::settings::is_open();
    }

    /// 场景键：只有会改变画面的因素才参与，用于跳过呼吸停顿期的重绘。
    /// 返回 (key, 当前毫秒)；调用方复用同一个 now_ms，避免重复取时钟。
    fn scene_key(&self, now_ms: u64) -> u64 {
        let anger = self.store.anger();
        let tier = self.store.tier();
        let progress = paint::tier_progress(anger, tier);
        let (breath, shake_x, shake_y) = doom_meter::face::motion_offsets(tier, now_ms, progress);
        let mut key = 0xcbf2_9ce4_8422_2325u64;
        let mut mix = |value: u64| {
            key ^= value;
            key = key.wrapping_mul(0x0000_0100_0000_01b3);
        };
        mix(anger as u64);
        mix(tier as u64);
        let zone = match self.zone {
            Zone::Outside => 0,
            Zone::Panel => 1,
            Zone::Grip => 2,
            Zone::Face => 3,
            Zone::Slider => 4,
            Zone::Zero => 5,
        };
        mix(zone);
        mix(self.focused as u64);
        mix(self.dragging_slider as u64);
        mix(self.blink as u64);
        mix(self.hover_bar_visible() as u64);
        mix(breath as u64);
        mix(shake_x as u64);
        mix(shake_y as u64);
        if let Some(toast) = self.toast.as_ref() {
            if Instant::now() < toast.until {
                mix(1);
                mix(toast.error as u64);
                for byte in toast.text.as_bytes() {
                    mix(*byte as u64);
                }
            }
        }
        key
    }

    fn update_tray_tip(&mut self, snapshot: &MoodSnapshot) {
        let tip = format!(
            "用户彻底怒了 · {} {}",
            snapshot.anger,
            snapshot.tier.label()
        );
        if tip != self.last_tray_tip {
            if let Some(tray) = &mut self.tray {
                tray.set_tooltip(&tip);
            }
            self.last_tray_tip = tip;
        }
    }

    fn after_change(&mut self, snapshot: &MoodSnapshot) {
        self.persist();
        self.update_tray_tip(snapshot);
        self.pin();
        self.invalidate();
    }

    fn set_anger(&mut self, value: i32, source: ChangeSource) {
        let snapshot = self.store.apply_change(value, source);
        if source == ChangeSource::Slider {
            // 拖动时限制落盘频率，松手时 commit_slider 会强制写一次
            self.pin();
            self.update_tray_tip(&snapshot);
            if self.last_persist.elapsed() >= Duration::from_millis(30) {
                self.last_persist = Instant::now();
                self.persist();
            }
            self.invalidate();
        } else {
            self.after_change(&snapshot);
        }
    }

    fn step_anger(&mut self, delta: i32, source: ChangeSource) {
        let snapshot = self.store.apply_step(delta, source);
        self.after_change(&snapshot);
    }

    fn toggle_visible(&mut self) {
        self.visible = !self.visible;
        self.config.visible = self.visible;
        if let Err(error) = config::save_config(&self.config) {
            log::log_event("CONFIG_WRITE_FAILED", &error);
        }
        unsafe {
            if self.visible {
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            } else {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
        }
        self.invalidate();
    }

    fn handle_command(&mut self, command: usize) {
        match command {
            tray::CMD_TOGGLE => self.toggle_visible(),
            tray::CMD_ZERO => {
                let snapshot = self.store.zero();
                self.after_change(&snapshot);
            }
            tray::CMD_HOTKEY => {
                crate::settings::show(self.hwnd, &self.config);
            }
            tray::CMD_EXIT => unsafe {
                // 用队列消息退出，避免在持有 App 状态时同步触发 WM_DESTROY
                let _ = PostMessageW(self.hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
            },
            tray::CMD_DECAY_OFF
            | tray::CMD_DECAY_SLOW
            | tray::CMD_DECAY_STANDARD
            | tray::CMD_DECAY_FAST
            | tray::CMD_DECAY_STEP => {
                let mode = match command {
                    tray::CMD_DECAY_OFF => DecayMode::Off,
                    tray::CMD_DECAY_SLOW => DecayMode::Slow,
                    tray::CMD_DECAY_STANDARD => DecayMode::Standard,
                    tray::CMD_DECAY_FAST => DecayMode::Fast,
                    _ => DecayMode::Step,
                };
                self.config.decay_mode = mode;
                if let Err(error) = config::save_config(&self.config) {
                    log::log_event("CONFIG_WRITE_FAILED", &error);
                }
                self.next_decay_at = Instant::now()
                    + Duration::from_millis(if mode == DecayMode::Step {
                        model::DECAY_STEP_INTERVAL_MS
                    } else {
                        model::DECAY_TICK_MS
                    });
                self.show_toast(mode.label(), false);
                self.invalidate();
            }
            _ => {}
        }
    }
}

thread_local! {
    static STARTED: Instant = Instant::now();
}

fn with_app<R>(fallback: R, handler: impl FnOnce(&mut App) -> R) -> R {
    APP.with(|cell| {
        let Some(mut app) = cell.borrow_mut().take() else {
            return fallback;
        };
        let result = handler(&mut app);
        *cell.borrow_mut() = Some(app);
        result
    })
}

fn loword(value: LPARAM) -> i32 {
    (value.0 as i16) as i32
}

/// 帧内容哈希（FNV-1a），用于跳过完全相同的画面上屏
fn frame_hash(buffer: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in buffer {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn hiword(value: LPARAM) -> i32 {
    ((value.0 >> 16) as i16) as i32
}

fn client_point(lparam: LPARAM, scale: f32) -> (f32, f32) {
    (loword(lparam) as f32 / scale, hiword(lparam) as f32 / scale)
}

fn zone_at(x: f32, y: f32, hover_bar: bool) -> Zone {
    if hover_bar && (124.0..164.0).contains(&x) && (227.0..251.0).contains(&y) {
        return Zone::Zero;
    }
    if (4.0..28.0).contains(&y) {
        return Zone::Grip;
    }
    if (12.0..140.0).contains(&x) && (32.0..160.0).contains(&y) {
        return Zone::Face;
    }
    if (148.0..172.0).contains(&x) && (32.0..208.0).contains(&y) {
        return Zone::Slider;
    }
    if (2.0..178.0).contains(&x) && (2.0..258.0).contains(&y) {
        return Zone::Panel;
    }
    Zone::Outside
}

fn set_cursor(zone: Zone) {
    unsafe {
        let cursor = match zone {
            Zone::Grip => LoadCursorW(HINSTANCE::default(), IDC_SIZEALL),
            Zone::Face | Zone::Slider | Zone::Zero => LoadCursorW(HINSTANCE::default(), IDC_HAND),
            _ => LoadCursorW(HINSTANCE::default(), IDC_ARROW),
        };
        if let Ok(cursor) = cursor {
            let _ = SetCursor(cursor);
        }
    }
}

unsafe extern "system" fn wndproc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_NCCREATE | WM_CREATE => return DefWindowProcW(hwnd, message, wparam, lparam),
        WM_PAINT => {
            let mut paint_struct = PAINTSTRUCT::default();
            unsafe {
                let _ = BeginPaint(hwnd, &mut paint_struct);
            }
            with_app(LRESULT(0), |app| {
                app.render();
                LRESULT(0)
            });
            unsafe {
                let _ = EndPaint(hwnd, &paint_struct);
            }
            return LRESULT(0);
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_TIMER => {
            with_app((), |app| app.tick());
            return LRESULT(0);
        }
        WM_COMMAND => {
            let command = wparam.0 & 0xffff;
            with_app((), |app| app.handle_command(command));
            return LRESULT(0);
        }
        WM_MOUSEMOVE => {
            with_app((), |app| {
                let (x, y) = client_point(lparam, app.scale);
                let hover_bar = app.hover_bar_visible();
                let zone = zone_at(x, y, hover_bar);
                if zone != app.zone {
                    app.zone = zone;
                    set_cursor(zone);
                    app.invalidate();
                }
                if !app.hover_window {
                    app.hover_window = true;
                    let mut track = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    unsafe {
                        let _ = TrackMouseEvent(&mut track);
                    }
                    app.invalidate();
                }
                if app.dragging_slider {
                    app.set_anger(model::value_from_y(y), ChangeSource::Slider);
                }
                if app.dragging_window {
                    let mut cursor = POINT::default();
                    unsafe {
                        let _ = GetCursorPos(&mut cursor);
                    }
                    let x = cursor.x - app.drag_offset.x;
                    let y = cursor.y - app.drag_offset.y;
                    unsafe {
                        let _ = SetWindowPos(
                            hwnd,
                            HWND_TOPMOST,
                            x,
                            y,
                            0,
                            0,
                            SWP_NOSIZE | SWP_NOACTIVATE,
                        );
                    }
                }
            });
            return LRESULT(0);
        }
        WM_MOUSELEAVE => {
            with_app((), |app| {
                app.hover_window = false;
                app.zone = Zone::Outside;
                app.invalidate();
            });
            return LRESULT(0);
        }
        WM_LBUTTONDOWN => {
            with_app((), |app| {
                let (x, y) = client_point(lparam, app.scale);
                let zone = zone_at(x, y, app.hover_bar_visible());
                app.zone = zone;
                match zone {
                    Zone::Grip => {
                        app.dragging_window = true;
                        let mut cursor = POINT::default();
                        unsafe {
                            let _ = GetCursorPos(&mut cursor);
                            let mut rect = windows::Win32::Foundation::RECT::default();
                            let _ = GetWindowRect(hwnd, &mut rect);
                            app.drag_offset = POINT {
                                x: cursor.x - rect.left,
                                y: cursor.y - rect.top,
                            };
                            SetCapture(hwnd);
                        }
                    }
                    Zone::Slider => {
                        app.dragging_slider = true;
                        unsafe {
                            SetCapture(hwnd);
                        }
                        app.set_anger(model::value_from_y(y), ChangeSource::Slider);
                    }
                    Zone::Face => {
                        let current = app.snapshot().anger;
                        let next = model::clamp_anger((current + model::CLICK_ANGER_DELTA) as f64);
                        if next != current {
                            app.set_anger(next, ChangeSource::Click);
                        } else {
                            app.pin();
                            app.invalidate();
                        }
                    }
                    Zone::Zero => {
                        let snapshot = app.store.zero();
                        app.after_change(&snapshot);
                    }
                    _ => {}
                }
            });
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            with_app((), |app| {
                if app.dragging_slider {
                    app.dragging_slider = false;
                    let snapshot = app.store.commit_slider();
                    app.after_change(&snapshot);
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                }
                if app.dragging_window {
                    app.dragging_window = false;
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                    app.save_position();
                }
            });
            return LRESULT(0);
        }
        WM_MOUSEWHEEL => {
            with_app((), |app| {
                let delta = ((wparam.0 >> 16) as i16) as i32;
                let step = if unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0 {
                    model::STEP_DELTA_FAST
                } else {
                    model::STEP_DELTA
                };
                let direction = if delta > 0 { 1 } else { -1 };
                app.step_anger(direction * step, ChangeSource::Wheel);
            });
            return LRESULT(0);
        }
        WM_KEYDOWN => {
            with_app((), |app| {
                let key = wparam.0 as u16;
                let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
                match key {
                    value if value == VK_UP.0 => app.step_anger(
                        if shift {
                            model::STEP_DELTA_FAST
                        } else {
                            model::STEP_DELTA
                        },
                        ChangeSource::Key,
                    ),
                    value if value == VK_DOWN.0 => app.step_anger(
                        -if shift {
                            model::STEP_DELTA_FAST
                        } else {
                            model::STEP_DELTA
                        },
                        ChangeSource::Key,
                    ),
                    value if value == VK_RIGHT.0 => app.step_anger(
                        if shift {
                            model::STEP_DELTA_FAST
                        } else {
                            model::STEP_DELTA
                        },
                        ChangeSource::Key,
                    ),
                    value if value == VK_LEFT.0 => app.step_anger(
                        -if shift {
                            model::STEP_DELTA_FAST
                        } else {
                            model::STEP_DELTA
                        },
                        ChangeSource::Key,
                    ),
                    value if value == VK_HOME.0 => app.set_anger(0, ChangeSource::Key),
                    value if value == VK_END.0 => app.set_anger(100, ChangeSource::Key),
                    _ => {}
                }
            });
            return LRESULT(0);
        }
        WM_SETFOCUS => {
            with_app((), |app| {
                app.focused = true;
                app.invalidate();
            });
            return LRESULT(0);
        }
        WM_KILLFOCUS => {
            with_app((), |app| {
                app.focused = false;
                app.invalidate();
            });
            return LRESULT(0);
        }
        WM_HOTKEY => {
            with_app((), |app| {
                let snapshot = app.store.apply_change(100, ChangeSource::Hotkey);
                app.after_change(&snapshot);
            });
            return LRESULT(0);
        }
        WM_DPICHANGED => {
            with_app((), |app| {
                app.scale = unsafe { GetDpiForWindow(hwnd) } as f32 / 96.0;
                let (width, height) = app.window_size();
                let suggested = unsafe { &*(lparam.0 as *const windows::Win32::Foundation::RECT) };
                unsafe {
                    let _ = SetWindowPos(
                        hwnd,
                        HWND_TOPMOST,
                        suggested.left,
                        suggested.top,
                        width,
                        height,
                        SWP_NOACTIVATE,
                    );
                }
                app.dib = None;
                app.invalidate();
            });
            return LRESULT(0);
        }
        tray::WM_TRAY_CALLBACK => {
            let event = lparam.0 as u32;
            if event == WM_LBUTTONUP {
                with_app((), |app| app.toggle_visible());
            } else if event == WM_RBUTTONUP {
                with_app((), |app| {
                    let command = match &app.tray {
                        Some(tray_item) => tray_item.show_menu(
                            hwnd,
                            app.config.decay_mode,
                            app.visible,
                            app.hotkey_ok,
                        ),
                        None => 0,
                    };
                    if command > 0 {
                        app.handle_command(command);
                    }
                    unsafe {
                        let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
                    }
                });
            }
            return LRESULT(0);
        }
        WM_CLOSE => {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            return LRESULT(0);
        }
        WM_DESTROY => {
            with_app((), |app| {
                app.store.flush_history();
                app.persist();
                let _ = config::write_heartbeat(false);
                if let Some(tray) = &mut app.tray {
                    tray.destroy();
                }
                hotkey::unregister(hwnd);
            });
            unsafe {
                PostQuitMessage(0);
            }
            return LRESULT(0);
        }
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

/// 把窗口限制在最近显示器的可视区域内。
fn clamp_position(x: i32, y: i32, width: i32, height: i32) -> (i32, i32) {
    unsafe {
        let mut rect = windows::Win32::Foundation::RECT {
            left: x,
            top: y,
            right: x + width,
            bottom: y + height,
        };
        let monitor = MonitorFromRect(&rect, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(monitor, &mut info).as_bool() {
            let work = info.rcWork;
            rect.left = rect.left.max(work.left).min(work.right - width);
            rect.top = rect.top.max(work.top).min(work.bottom - height);
            (rect.left, rect.top)
        } else {
            (x, y)
        }
    }
}

/// 启动阶段打点：仅在设置 DOOM_METER_BOOT_TRACE 时写入临时文件，用于排查启动耗时
pub fn boot_trace(stage: &str) {
    let Ok(path) = std::env::var("DOOM_METER_BOOT_TRACE") else {
        return;
    };
    let line = format!(
        "{} {:>8.2} ms {stage}\n",
        model::now_iso(),
        BOOT_EPOCH.with(|start| start.elapsed().as_secs_f64() * 1000.0)
    );
    use std::io::Write as _;
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = file.write_all(line.as_bytes());
    }
}

thread_local! {
    static BOOT_EPOCH: Instant = Instant::now();
}

pub fn run() {
    boot_trace("run() 进入");
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        boot_trace("DPI 感知已设置");

        let instance = GetModuleHandleW(None).unwrap_or_default();
        let wndclass = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: HINSTANCE(instance.0),
            hIcon: HICON::default(),
            hCursor: LoadCursorW(HINSTANCE::default(), IDC_ARROW).unwrap_or_default(),
            hbrBackground: windows::Win32::Graphics::Gdi::HBRUSH::default(),
            lpszMenuName: PCWSTR::null(),
            lpszClassName: CLASS_NAME,
            hIconSm: HICON::default(),
        };
        let _ = RegisterClassExW(&wndclass);
        boot_trace("窗口类注册完成");

        let settings = config::load_config();
        boot_trace("配置读取完成");
        let mut store = MoodStore::new();
        if let Some(state) = config::read_state() {
            store.restore(&state);
        }
        boot_trace("状态恢复完成");

        let (width, height) = (model::WINDOW_WIDTH, model::WINDOW_HEIGHT);
        let default_x = 0;
        let default_y = 0;
        let hwnd = match CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            CLASS_NAME,
            WINDOW_TITLE,
            WS_POPUP,
            default_x,
            default_y,
            width,
            height,
            HWND::default(),
            HMENU::default(),
            HINSTANCE(instance.0),
            None,
        ) {
            Ok(hwnd) => hwnd,
            Err(error) => {
                log::log_event("WINDOW_CREATE_FAILED", &error.message());
                return;
            }
        };

        let scale = GetDpiForWindow(hwnd) as f32 / 96.0;
        boot_trace("窗口创建完成");
        let physical_width = (width as f32 * scale).round() as i32;
        let physical_height = (height as f32 * scale).round() as i32;

        let mut work = windows::Win32::Foundation::RECT::default();
        let _ = SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some(&mut work as *mut _ as *mut c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
        let configured = match (settings.window_x, settings.window_y) {
            (Some(x), Some(y)) => (x, y),
            _ => (
                work.right - physical_width - 16,
                work.bottom - physical_height - 16,
            ),
        };
        let (x, y) = clamp_position(configured.0, configured.1, physical_width, physical_height);

        let _ = SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            x,
            y,
            physical_width,
            physical_height,
            SWP_NOACTIVATE,
        );

        let tray = Tray::create(hwnd, "用户彻底怒了").ok();
        boot_trace("托盘创建完成");
        let hotkey_ok = hotkey::register(hwnd, &settings.hotkey).is_ok();
        boot_trace("快捷键注册完成");
        let initial_decay_ms = if settings.decay_mode == DecayMode::Step {
            model::DECAY_STEP_INTERVAL_MS
        } else {
            model::DECAY_TICK_MS
        };

        APP.with(|cell| {
            *cell.borrow_mut() = Some(App {
                hwnd,
                store,
                config: settings,
                tray,
                dib: None,
                background: paint::Background::new(),
                scale,
                zone: Zone::Outside,
                hover_window: false,
                dragging_slider: false,
                dragging_window: false,
                drag_offset: POINT { x: 0, y: 0 },
                focused: false,
                blink: false,
                next_blink_at: Instant::now() + Duration::from_millis(4000),
                blink_until: None,
                toast: None,
                pin_until: None,
                last_heartbeat: Instant::now(),
                next_decay_at: Instant::now() + Duration::from_millis(initial_decay_ms),
                last_persist: Instant::now(),
                first_frame: true,
                last_frame_hash: 0,
                last_scene_key: 0,
                settings_was_open: false,
                hotkey_ok,
                visible: true,
                rng: 0x9E37_79B9_7F4A_7C15,
                last_tray_tip: String::new(),
            });
        });

        let _ = config::write_heartbeat(true);
        with_app((), |app| {
            let snapshot = app.snapshot();
            app.update_tray_tip(&snapshot);
        });

        if !app_visible() {
            let _ = ShowWindow(hwnd, SW_HIDE);
        } else {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        // 100ms 一跳：呼吸/抖动都是整数像素，10fps 已足够；输入事件由消息即时处理。
        let _ = SetTimer(hwnd, TIMER_ID, 100, None);
        boot_trace("窗口显示、进入消息循环");

        let mut message = MSG::default();
        while GetMessageW(&mut message, HWND::default(), 0, 0).into() {
            if crate::settings::pretranslate(&message) {
                continue;
            }
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

fn app_visible() -> bool {
    APP.with(|cell| {
        cell.borrow()
            .as_ref()
            .map(|app| app.visible)
            .unwrap_or(true)
    })
}
