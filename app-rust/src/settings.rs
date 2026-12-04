//! 原生「快捷键设置」窗口：320×200 无边框置顶。
//!
//! 交互与 Electron 版 `src/settings/settings.ts` 对齐：
//! - 点击捕获框进入捕获；按下含修饰键的组合键后显示待保存值
//! - 保存时先注销旧热键、注册新值，成功后写 config 并关闭
//! - 冲突/非法给出中文提示；失败恢复旧热键；Esc 取消
//!
//! 非模态：设置窗口与挂件共用主消息循环，心跳和 MCP 不受影响。

use std::cell::RefCell;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreatePen, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint,
    FillRect, GetMonitorInfoW, GetStockObject, InvalidateRect, LineTo, MonitorFromWindow, MoveToEx,
    Rectangle, SelectObject, SetBkMode, SetMapMode, SetTextColor, SetViewportExtEx, SetWindowExtEx,
    TextOutW, DRAW_TEXT_FORMAT, HGDIOBJ, MM_ANISOTROPIC, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    NULL_BRUSH, PAINTSTRUCT, PS_SOLID, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{DRAWITEMSTRUCT, ODS_DISABLED, ODS_FOCUS, ODS_SELECTED};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, GetAsyncKeyState, SetFocus, VK_CONTROL, VK_ESCAPE, VK_LWIN, VK_MENU, VK_RWIN,
    VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::Win32::UI::WindowsAndMessaging::{GetClientRect, GetParent};

use crate::hotkey;
use doom_meter::config;
use doom_meter::model::Config;

const CLASS_NAME: PCWSTR = w!("DoomMeterHotkeySettings");
const WIDTH: i32 = 320;
const HEIGHT: i32 = 200;

const CAPTURE_ID: i32 = 1001;
const SAVE_ID: i32 = 1002;
const CANCEL_ID: i32 = 1003;

const CAPTURE_RECT: RECT = RECT {
    left: 20,
    top: 60,
    right: 300,
    bottom: 100,
};

// COLORREF 是 0x00BBGGRR
const BG_PANEL: COLORREF = COLORREF(0x0015_1515);
const BG_DEEP: COLORREF = COLORREF(0x000B_0B0B);
const METAL_1: COLORREF = COLORREF(0x002A_2A2A);
const METAL_2: COLORREF = COLORREF(0x003A_3A3A);
const METAL_HI: COLORREF = COLORREF(0x005A_5A5A);
const BONE: COLORREF = COLORREF(0x00B8_CFD8);
const BONE_DIM: COLORREF = COLORREF(0x0083_949B);
const FOCUS: COLORREF = COLORREF(0x00C9_E6F2);
const ERROR_TEXT: COLORREF = COLORREF(0x006B_7AFF);

struct State {
    hwnd: HWND,
    parent: HWND,
    scale: f32,
    config: Config,
    current: String,
    pending: Option<String>,
    capturing: bool,
    error: String,
    closed: bool,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

/// 打开设置窗口；已打开则提到前台。
pub fn show(parent: HWND, config: &Config) {
    if let Ok(existing) = unsafe { FindWindowW(CLASS_NAME, PCWSTR::null()) } {
        if !existing.is_invalid() {
            unsafe {
                let _ = ShowWindow(existing, SW_SHOW);
                let _ = SetForegroundWindow(existing);
            }
            return;
        }
    }

    let instance = unsafe { GetModuleHandleW(None).unwrap_or_default() };
    let scale = unsafe { GetDpiForWindow(parent) as f32 / 96.0 }.clamp(0.75, 4.0);
    let physical_w = (WIDTH as f32 * scale).round() as i32;
    let physical_h = (HEIGHT as f32 * scale).round() as i32;
    let class = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(wndproc),
        hInstance: HINSTANCE(instance.0),
        hCursor: unsafe { LoadCursorW(HINSTANCE::default(), IDC_ARROW).unwrap_or_default() },
        hbrBackground: unsafe { CreateSolidBrush(BG_PANEL) },
        lpszClassName: CLASS_NAME,
        ..Default::default()
    };
    let _ = unsafe { RegisterClassExW(&class) };

    let hwnd = match unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            CLASS_NAME,
            w!("快捷键设置"),
            WS_POPUP | WS_BORDER,
            0,
            0,
            physical_w,
            physical_h,
            parent,
            HMENU::default(),
            HINSTANCE(instance.0),
            None,
        )
    } {
        Ok(hwnd) => hwnd,
        Err(_) => return,
    };

    STATE.with(|cell| {
        *cell.borrow_mut() = Some(State {
            hwnd,
            parent,
            scale,
            config: config.clone(),
            current: config.hotkey.clone(),
            pending: None,
            capturing: false,
            error: String::new(),
            closed: false,
        });
    });

    create_controls(hwnd, scale);
    center_over_parent(hwnd, parent, scale);
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
    }
}

/// 设置窗口是否仍打开（主循环可据此决定是否继续跑挂件逻辑）
pub fn is_open() -> bool {
    STATE.with(|cell| cell.borrow().is_some())
}

fn center_over_parent(hwnd: HWND, parent: HWND, scale: f32) {
    let width = (WIDTH as f32 * scale).round() as i32;
    let height = (HEIGHT as f32 * scale).round() as i32;
    let mut rect = RECT::default();
    unsafe {
        if GetWindowRect(parent, &mut rect).is_err() {
            return;
        }
        let mut x = rect.left + ((rect.right - rect.left) - width) / 2;
        let mut y = rect.top + ((rect.bottom - rect.top) - height) / 2;

        // 挂件常贴屏幕右缘，居中后设置窗口可能越界；夹到当前显示器工作区内
        let monitor = MonitorFromWindow(parent, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(monitor, &mut info).as_bool() {
            let work = info.rcWork;
            x = x.max(work.left).min(work.right - width);
            y = y.max(work.top).min(work.bottom - height);
        }
        let _ = SetWindowPos(hwnd, HWND_TOPMOST, x, y, width, height, SWP_NOACTIVATE);
    }
}

fn create_controls(hwnd: HWND, scale: f32) {
    unsafe {
        let instance = GetModuleHandleW(None).unwrap_or_default();
        for (id, x, y, w, h, disabled) in [
            (SAVE_ID, 260, 156, 40, 24, true),
            (CANCEL_ID, 212, 156, 40, 24, false),
        ] {
            let x = (x as f32 * scale).round() as i32;
            let y = (y as f32 * scale).round() as i32;
            let w = (w as f32 * scale).round() as i32;
            let h = (h as f32 * scale).round() as i32;
            let mut style = WINDOW_STYLE(
                WS_CHILD.0 | WS_VISIBLE.0 | BS_PUSHBUTTON as u32 | BS_OWNERDRAW as u32,
            );
            if disabled {
                style.0 |= WS_DISABLED.0;
            }
            let _ = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("BUTTON"),
                PCWSTR::null(),
                style,
                x,
                y,
                w,
                h,
                hwnd,
                HMENU(id as usize as *mut _),
                HINSTANCE(instance.0),
                None,
            );
            if let Ok(child) = GetDlgItem(hwnd, id) {
                let font = CreateFontW(
                    -((12.0 * scale).round() as i32).max(1),
                    0,
                    0,
                    0,
                    500,
                    0,
                    0,
                    0,
                    1,
                    0,
                    0,
                    5,
                    0,
                    w!("Microsoft YaHei UI"),
                );
                let _ = SendMessageW(child, WM_SETFONT, WPARAM(font.0 as usize), LPARAM(1));
            }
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
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            let scale = STATE.with(|cell| cell.borrow().as_ref().map(|s| s.scale).unwrap_or(1.0));
            paint(hwnd, hdc, scale);
            let _ = EndPaint(hwnd, &ps);
            return LRESULT(0);
        }
        WM_DRAWITEM => {
            draw_button(&*(lparam.0 as *const DRAWITEMSTRUCT));
            return LRESULT(1);
        }
        WM_COMMAND => {
            let id = (wparam.0 & 0xffff) as i32;
            let code = ((wparam.0 >> 16) & 0xffff) as u32;
            if code == BN_CLICKED {
                match id {
                    CAPTURE_ID => begin_capture(hwnd),
                    SAVE_ID => save(hwnd),
                    CANCEL_ID => close(hwnd),
                    _ => {}
                }
            }
            return LRESULT(0);
        }
        WM_LBUTTONDOWN => {
            let scale = STATE.with(|cell| cell.borrow().as_ref().map(|s| s.scale).unwrap_or(1.0));
            let x = (lparam.0 & 0xffff) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xffff) as i16 as i32;
            let left = (CAPTURE_RECT.left as f32 * scale).round() as i32;
            let top = (CAPTURE_RECT.top as f32 * scale).round() as i32;
            let right = (CAPTURE_RECT.right as f32 * scale).round() as i32;
            let bottom = (CAPTURE_RECT.bottom as f32 * scale).round() as i32;
            if (left..=right).contains(&x) && (top..=bottom).contains(&y) {
                begin_capture(hwnd);
            }
            return LRESULT(0);
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            if handle_key(hwnd, wparam.0 as u32) {
                return LRESULT(0);
            }
        }
        WM_ACTIVATE => {
            // 失焦结束捕获（与旧版 blur 一致）
            if (wparam.0 & 0xffff) == WA_INACTIVE as usize {
                STATE.with(|cell| {
                    if let Some(state) = cell.borrow_mut().as_mut() {
                        state.capturing = false;
                    }
                });
                let _ = InvalidateRect(hwnd, None, false);
            }
            return LRESULT(0);
        }
        WM_CLOSE => {
            close(hwnd);
            return LRESULT(0);
        }
        WM_DESTROY => {
            let parent = STATE.with(|cell| {
                let mut slot = cell.borrow_mut();
                if let Some(state) = slot.as_mut() {
                    state.closed = true;
                    state.parent
                } else {
                    HWND::default()
                }
            });
            if !parent.is_invalid() {
                let _ = EnableWindow(parent, true);
            }
            // 状态保留到 WM_NCDESTROY 之后由 take_state 取走
            return LRESULT(0);
        }
        WM_NCDESTROY => {
            STATE.with(|cell| {
                *cell.borrow_mut() = None;
            });
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(hwnd, message, wparam, lparam)
}

/// 主消息循环在 TranslateMessage 之前调用。
/// 设置窗口打开时，把按键统一交给它处理（按钮拥有焦点时也能收到）。
pub fn pretranslate(message: &MSG) -> bool {
    let target = STATE.with(|cell| cell.borrow().as_ref().map(|s| s.hwnd));
    let Some(hwnd) = target else { return false };
    if message.hwnd != hwnd && !is_descendant(message.hwnd, hwnd) {
        return false;
    }
    if message.message == WM_KEYDOWN || message.message == WM_SYSKEYDOWN {
        return handle_key(hwnd, message.wParam.0 as u32);
    }
    false
}

fn is_descendant(child: HWND, parent: HWND) -> bool {
    unsafe {
        let mut current = child;
        while !current.is_invalid() {
            if current == parent {
                return true;
            }
            current = GetParent(current).unwrap_or_default();
        }
    }
    false
}

/// 返回 true 表示按键已被设置窗口消费
fn handle_key(hwnd: HWND, vk: u32) -> bool {
    if vk == VK_ESCAPE.0 as u32 {
        close(hwnd);
        return true;
    }
    let capturing = STATE.with(|cell| cell.borrow().as_ref().map(|s| s.capturing).unwrap_or(false));
    if !capturing {
        return false;
    }
    if let Some(spec) = accelerator_from_key(vk) {
        STATE.with(|cell| {
            if let Some(state) = cell.borrow_mut().as_mut() {
                state.error.clear();
                state.pending = Some(spec);
                state.capturing = false;
            }
        });
        unsafe {
            if let Ok(save) = GetDlgItem(hwnd, SAVE_ID) {
                let _ = EnableWindow(save, true);
            }
            let _ = InvalidateRect(hwnd, None, false);
        }
    } else if !has_modifier() {
        set_error(hwnd, "需包含至少一个修饰键");
    }
    true
}

fn begin_capture(hwnd: HWND) {
    STATE.with(|cell| {
        if let Some(state) = cell.borrow_mut().as_mut() {
            state.capturing = true;
            state.pending = None;
            state.error.clear();
        }
    });
    unsafe {
        if let Ok(save) = GetDlgItem(hwnd, SAVE_ID) {
            let _ = EnableWindow(save, false);
        }
        // 捕获期间注销旧热键，避免按下组合键触发挂件
        if let Some(parent) = STATE.with(|cell| cell.borrow().as_ref().map(|s| s.parent)) {
            hotkey::unregister(parent);
        }
        let _ = SetFocus(hwnd);
        let _ = InvalidateRect(hwnd, None, false);
    }
}

fn save(hwnd: HWND) {
    let (parent, spec, previous) = STATE.with(|cell| {
        let state = cell.borrow();
        (
            state.as_ref().map(|s| s.parent).unwrap_or_default(),
            state.as_ref().and_then(|s| s.pending.clone()),
            state
                .as_ref()
                .map(|s| s.current.clone())
                .unwrap_or_default(),
        )
    });
    let Some(spec) = spec else { return };

    if let Err(code) = hotkey::register(parent, &spec) {
        // 注册失败：恢复旧热键，保留旧配置
        if !previous.is_empty() {
            let _ = hotkey::register(parent, &previous);
        }
        let message = match code.as_str() {
            "HOTKEY_CONFLICT" => "被其他程序占用",
            "HOTKEY_INVALID" => "需包含至少一个修饰键",
            _ => "快捷键服务不可用",
        };
        set_error(hwnd, message);
        return;
    }

    let saved = STATE.with(|cell| {
        let mut slot = cell.borrow_mut();
        let Some(state) = slot.as_mut() else {
            return false;
        };
        state.config.hotkey = spec.clone();
        match config::save_config(&state.config) {
            Ok(()) => {
                state.current = spec;
                state.pending = None;
                true
            }
            Err(_) => {
                state.error = "配置写入失败".to_string();
                false
            }
        }
    });
    if saved {
        close(hwnd);
    } else {
        unsafe {
            let _ = InvalidateRect(hwnd, None, false);
        }
    }
}

fn set_error(hwnd: HWND, message: &str) {
    STATE.with(|cell| {
        if let Some(state) = cell.borrow_mut().as_mut() {
            state.error = message.to_string();
        }
    });
    unsafe {
        let _ = InvalidateRect(hwnd, None, false);
    }
}

fn close(hwnd: HWND) {
    unsafe {
        let _ = DestroyWindow(hwnd);
    }
}

fn has_modifier() -> bool {
    key_down(VK_CONTROL.0 as i32)
        || key_down(VK_MENU.0 as i32)
        || key_down(VK_SHIFT.0 as i32)
        || key_down(VK_LWIN.0 as i32)
        || key_down(VK_RWIN.0 as i32)
}

/// 读取全局物理按键状态。设置窗口可能通过 PostMessage 收到按键，
/// 此时当前线程的队列状态不含修饰键，GetKeyState 会漏判。
fn key_down(vk: i32) -> bool {
    unsafe { (GetAsyncKeyState(vk) as u16 & 0x8000) != 0 }
}

fn accelerator_from_key(vk: u32) -> Option<String> {
    if matches!(
        vk,
        0x10 | 0x11 | 0x12 | 0x5B | 0x5C | 0xA0 | 0xA1 | 0xA2 | 0xA3 | 0xA4 | 0xA5
    ) {
        return None;
    }
    if !has_modifier() {
        return None;
    }
    let mut parts: Vec<String> = Vec::new();
    if key_down(VK_CONTROL.0 as i32) {
        parts.push("Control".to_string());
    }
    if key_down(VK_MENU.0 as i32) {
        parts.push("Alt".to_string());
    }
    if key_down(VK_SHIFT.0 as i32) {
        parts.push("Shift".to_string());
    }
    if key_down(VK_LWIN.0 as i32) || key_down(VK_RWIN.0 as i32) {
        parts.push("Meta".to_string());
    }
    let key = match vk {
        0x20 => "Space".to_string(),
        0x1B => "Esc".to_string(),
        0x25 => "Left".to_string(),
        0x26 => "Up".to_string(),
        0x27 => "Right".to_string(),
        0x28 => "Down".to_string(),
        0x70..=0x87 => format!("F{}", vk - 0x6F),
        0x30..=0x39 | 0x41..=0x5A => char::from_u32(vk)?.to_ascii_uppercase().to_string(),
        _ => return None,
    };
    parts.push(key);
    Some(parts.join("+"))
}

fn paint(hwnd: HWND, hdc: windows::Win32::Graphics::Gdi::HDC, _scale: f32) {
    unsafe {
        // 逻辑坐标固定 320×200，按客户区实际像素等比缩放（高 DPI 下不缩小）
        let mut client = RECT::default();
        let _ = GetClientRect(hwnd, &mut client);
        let viewport_w = (client.right - client.left).max(1);
        let viewport_h = (client.bottom - client.top).max(1);
        let _ = SetMapMode(hdc, MM_ANISOTROPIC);
        let _ = SetWindowExtEx(hdc, WIDTH, HEIGHT, None);
        let _ = SetViewportExtEx(hdc, viewport_w, viewport_h, None);

        let rect = RECT {
            left: 0,
            top: 0,
            right: WIDTH,
            bottom: HEIGHT,
        };
        let brush = CreateSolidBrush(BG_PANEL);
        let _ = FillRect(hdc, &rect, brush);
        let _ = DeleteObject(HGDIOBJ(brush.0));

        let _ = SetBkMode(hdc, TRANSPARENT);

        let title_font = CreateFontW(
            -13,
            0,
            0,
            0,
            600,
            0,
            0,
            0,
            1,
            0,
            0,
            5,
            0,
            w!("Microsoft YaHei UI"),
        );
        let old = SelectObject(hdc, HGDIOBJ(title_font.0));
        let _ = SetTextColor(hdc, BONE);
        let title: Vec<u16> = "快捷键设置"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let _ = TextOutW(hdc, 20, 14, &title);
        let _ = SelectObject(hdc, old);
        let _ = DeleteObject(HGDIOBJ(title_font.0));

        let hint_font = CreateFontW(
            -12,
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            1,
            0,
            0,
            5,
            0,
            w!("Microsoft YaHei UI"),
        );
        let old = SelectObject(hdc, HGDIOBJ(hint_font.0));
        let _ = SetTextColor(hdc, BONE_DIM);
        let hint: Vec<u16> = "按下一个组合键，需包含至少一个修饰键"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let _ = TextOutW(hdc, 20, 36, &hint);
        let _ = SelectObject(hdc, old);
        let _ = DeleteObject(HGDIOBJ(hint_font.0));

        // 捕获框：深色底 + 虚线/实线边框 + 居中的当前值
        let capturing =
            STATE.with(|cell| cell.borrow().as_ref().map(|s| s.capturing).unwrap_or(false));
        let capture_bg = CreateSolidBrush(BG_DEEP);
        let _ = FillRect(hdc, &CAPTURE_RECT, capture_bg);
        let _ = DeleteObject(HGDIOBJ(capture_bg.0));
        let border_color = if capturing { FOCUS } else { METAL_2 };
        let pen = CreatePen(PS_SOLID, 1, border_color);
        let old_pen = SelectObject(hdc, HGDIOBJ(pen.0));
        let old_brush = SelectObject(hdc, HGDIOBJ(GetStockObject(NULL_BRUSH).0));
        let _ = Rectangle(
            hdc,
            CAPTURE_RECT.left,
            CAPTURE_RECT.top,
            CAPTURE_RECT.right,
            CAPTURE_RECT.bottom,
        );
        let _ = SelectObject(hdc, old_brush);
        let _ = SelectObject(hdc, old_pen);
        let _ = DeleteObject(HGDIOBJ(pen.0));

        let capture_text = STATE.with(|cell| {
            cell.borrow()
                .as_ref()
                .map(|state| {
                    if state.capturing {
                        "等待输入…".to_string()
                    } else {
                        state
                            .pending
                            .clone()
                            .unwrap_or_else(|| state.current.clone())
                    }
                })
                .unwrap_or_default()
        });
        let mono = CreateFontW(-13, 0, 0, 0, 500, 0, 0, 0, 1, 0, 0, 5, 0, w!("Consolas"));
        let old = SelectObject(hdc, HGDIOBJ(mono.0));
        let _ = SetTextColor(hdc, if capturing { BONE_DIM } else { BONE });
        let mut wide: Vec<u16> = capture_text.encode_utf16().collect();
        let mut text_rect = CAPTURE_RECT;
        let _ = DrawTextW(
            hdc,
            &mut wide,
            &mut text_rect,
            DRAW_TEXT_FORMAT(0x0001 | 0x0004 | 0x0020 | 0x0800),
        );
        let _ = SelectObject(hdc, old);
        let _ = DeleteObject(HGDIOBJ(mono.0));

        let error = STATE.with(|cell| {
            cell.borrow()
                .as_ref()
                .map(|s| s.error.clone())
                .unwrap_or_default()
        });
        if !error.is_empty() {
            let _ = SetTextColor(hdc, ERROR_TEXT);
            let font = CreateFontW(
                -12,
                0,
                0,
                0,
                400,
                0,
                0,
                0,
                1,
                0,
                0,
                5,
                0,
                w!("Microsoft YaHei UI"),
            );
            let old = SelectObject(hdc, HGDIOBJ(font.0));
            let mut wide: Vec<u16> = error.encode_utf16().collect();
            let mut error_rect = RECT {
                left: 20,
                top: 106,
                right: 300,
                bottom: 150,
            };
            let _ = DrawTextW(
                hdc,
                &mut wide,
                &mut error_rect,
                DRAW_TEXT_FORMAT(0x0020 | 0x0004 | 0x0800), // VCENTER | WORDBREAK | NOPREFIX
            );
            let _ = SelectObject(hdc, old);
            let _ = DeleteObject(HGDIOBJ(font.0));
        }

        // 四角铆钉
        for (x, y) in [
            (4, 4),
            (WIDTH - 8, 4),
            (4, HEIGHT - 8),
            (WIDTH - 8, HEIGHT - 8),
        ] {
            let brush = CreateSolidBrush(METAL_HI);
            let dot = RECT {
                left: x,
                top: y,
                right: x + 4,
                bottom: y + 4,
            };
            let _ = FillRect(hdc, &dot, brush);
            let _ = DeleteObject(HGDIOBJ(brush.0));
        }
    }
}

fn draw_button(dis: &DRAWITEMSTRUCT) {
    unsafe {
        let hdc = dis.hDC;
        // dis.rcItem 是相对按钮客户区的坐标；保持原样使用。
        let rect = dis.rcItem;
        let selected = (dis.itemState.0 & ODS_SELECTED.0) != 0;
        let disabled = (dis.itemState.0 & ODS_DISABLED.0) != 0;
        let background = if selected { METAL_2 } else { METAL_1 };
        let brush = CreateSolidBrush(background);
        let _ = FillRect(hdc, &rect, brush);
        let _ = DeleteObject(HGDIOBJ(brush.0));

        let pen_hi = CreatePen(PS_SOLID, 1, METAL_HI);
        let pen_ink = CreatePen(PS_SOLID, 1, BG_DEEP);
        let old = SelectObject(hdc, HGDIOBJ(pen_hi.0));
        let _ = MoveToEx(hdc, rect.left, rect.top, None);
        let _ = LineTo(hdc, rect.right, rect.top);
        let _ = MoveToEx(hdc, rect.left, rect.top, None);
        let _ = LineTo(hdc, rect.left, rect.bottom);
        let _ = SelectObject(hdc, old);
        let old = SelectObject(hdc, HGDIOBJ(pen_ink.0));
        let _ = MoveToEx(hdc, rect.left, rect.bottom - 1, None);
        let _ = LineTo(hdc, rect.right, rect.bottom - 1);
        let _ = MoveToEx(hdc, rect.right - 1, rect.top, None);
        let _ = LineTo(hdc, rect.right - 1, rect.bottom);
        let _ = SelectObject(hdc, old);
        let _ = DeleteObject(HGDIOBJ(pen_hi.0));
        let _ = DeleteObject(HGDIOBJ(pen_ink.0));

        let text = match dis.CtlID as i32 {
            CAPTURE_ID => STATE.with(|cell| {
                cell.borrow()
                    .as_ref()
                    .map(|state| {
                        if state.capturing {
                            "等待输入…".to_string()
                        } else {
                            state
                                .pending
                                .clone()
                                .unwrap_or_else(|| state.current.clone())
                        }
                    })
                    .unwrap_or_default()
            }),
            SAVE_ID => "保存".to_string(),
            _ => "取消".to_string(),
        };
        let _ = SetBkMode(hdc, TRANSPARENT);
        let _ = SetTextColor(hdc, if disabled { BONE_DIM } else { BONE });
        let mut wide: Vec<u16> = text.encode_utf16().collect();
        let mut text_rect = RECT {
            left: rect.left + 4,
            top: rect.top,
            right: rect.right - 4,
            bottom: rect.bottom,
        };
        let _ = DrawTextW(
            hdc,
            &mut wide,
            &mut text_rect,
            DRAW_TEXT_FORMAT(0x0001 | 0x0004 | 0x0020 | 0x0800),
        );

        if (dis.itemState.0 & ODS_FOCUS.0) != 0 && !disabled {
            let focus = RECT {
                left: rect.left + 2,
                top: rect.top + 2,
                right: rect.right - 2,
                bottom: rect.bottom - 2,
            };
            let pen = CreatePen(PS_SOLID, 1, FOCUS);
            let old = SelectObject(hdc, HGDIOBJ(pen.0));
            let old_brush = SelectObject(hdc, HGDIOBJ(GetStockObject(NULL_BRUSH).0));
            let _ = Rectangle(hdc, focus.left, focus.top, focus.right, focus.bottom);
            let _ = SelectObject(hdc, old_brush);
            let _ = SelectObject(hdc, old);
            let _ = DeleteObject(HGDIOBJ(pen.0));
        }
    }
}
