//! 托盘图标与右键菜单（Shell_NotifyIcon + 原生弹出菜单）。

use doom_meter::face;
use doom_meter::model::{DecayMode, Tier};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{BOOL, HWND, POINT};
use windows::Win32::Graphics::Gdi::{DeleteObject, HGDIOBJ};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, DestroyIcon, DestroyMenu, GetCursorPos,
    SetForegroundWindow, TrackPopupMenu, HICON, ICONINFO, MENU_ITEM_FLAGS, MF_CHECKED, MF_GRAYED,
    MF_POPUP, MF_SEPARATOR, MF_STRING, TPM_RETURNCMD, TPM_RIGHTBUTTON,
};

pub const WM_TRAY_CALLBACK: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 1;

pub const CMD_TOGGLE: usize = 1;
pub const CMD_ZERO: usize = 2;
pub const CMD_HOTKEY: usize = 3;
pub const CMD_EXIT: usize = 4;
pub const CMD_DECAY_OFF: usize = 10;
pub const CMD_DECAY_SLOW: usize = 11;
pub const CMD_DECAY_STANDARD: usize = 12;
pub const CMD_DECAY_FAST: usize = 13;
pub const CMD_DECAY_STEP: usize = 14;

const TRAY_ID: u32 = 1;

fn copy_wide<const N: usize>(target: &mut [u16; N], text: &str) {
    let mut index = 0;
    for unit in text.encode_utf16() {
        if index + 1 >= N {
            break;
        }
        target[index] = unit;
        index += 1;
    }
    target[index] = 0;
}

/// 用像素脸生成 32×32 托盘图标。
fn build_icon(tier: Tier) -> HICON {
    let grid = face::render(tier, 0, false);

    // 颜色位图：32bpp BGRA（图标不做预乘）
    let mut pixels = vec![0u8; 32 * 32 * 4];
    for (index, slot) in grid.iter().enumerate() {
        let rgba = face::palette(*slot);
        if rgba[3] == 0 {
            continue;
        }
        let offset = index * 4;
        pixels[offset] = rgba[2];
        pixels[offset + 1] = rgba[1];
        pixels[offset + 2] = rgba[0];
        pixels[offset + 3] = rgba[3];
    }

    unsafe {
        let color = windows::Win32::Graphics::Gdi::CreateBitmap(
            32,
            32,
            1,
            32,
            Some(pixels.as_ptr() as *const core::ffi::c_void),
        );
        // 掩码位图：0 = 不透明
        let mask_bits = [0u8; 32 * 4];
        let mask = windows::Win32::Graphics::Gdi::CreateBitmap(
            32,
            32,
            1,
            1,
            Some(mask_bits.as_ptr() as *const core::ffi::c_void),
        );

        let info = ICONINFO {
            fIcon: BOOL(1),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask,
            hbmColor: color,
        };
        let icon = CreateIconIndirect(&info).unwrap_or_default();
        let _ = DeleteObject(HGDIOBJ(color.0));
        let _ = DeleteObject(HGDIOBJ(mask.0));
        icon
    }
}

/// 托盘控制器：持有 NOTIFYICONDATAW 与图标句柄。
pub struct Tray {
    data: NOTIFYICONDATAW,
    icon: HICON,
    alert_icon: Option<HICON>,
}

impl Tray {
    pub fn create(hwnd: HWND, tooltip: &str) -> Result<Self, String> {
        let icon = build_icon(Tier::Calm);
        let mut data = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: TRAY_ID,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: WM_TRAY_CALLBACK,
            hIcon: icon,
            ..Default::default()
        };
        copy_wide(&mut data.szTip, tooltip);

        let ok = unsafe { Shell_NotifyIconW(NIM_ADD, &data) };
        if ok.as_bool() {
            Ok(Self {
                data,
                icon,
                alert_icon: None,
            })
        } else {
            unsafe {
                let _ = DestroyIcon(icon);
            }
            Err("TRAY_UNAVAILABLE".to_string())
        }
    }

    pub fn set_tooltip(&mut self, text: &str) {
        copy_wide(&mut self.data.szTip, text);
        self.data.uFlags = NIF_TIP;
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &self.data);
        }
    }

    /// 红色脉冲：隐藏态按快捷键时切到核爆脸图标，结束后切回（FB-018）
    pub fn set_alert(&mut self, on: bool) {
        let icon = if on {
            *self.alert_icon.get_or_insert_with(|| build_icon(Tier::Nuclear))
        } else {
            self.icon
        };
        self.data.hIcon = icon;
        self.data.uFlags = NIF_ICON;
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &self.data);
        }
    }

    pub fn destroy(&mut self) {
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &self.data);
            let _ = DestroyIcon(self.icon);
            if let Some(icon) = self.alert_icon.take() {
                let _ = DestroyIcon(icon);
            }
        }
    }

    /// 弹出右键菜单，返回被点击的命令编号。
    pub fn show_menu(&self, hwnd: HWND, decay: DecayMode, visible: bool, hotkey_ok: bool) -> usize {
        unsafe {
            let Ok(menu) = CreatePopupMenu() else {
                return 0;
            };
            let Ok(decay_menu) = CreatePopupMenu() else {
                let _ = DestroyMenu(menu);
                return 0;
            };

            let _ = AppendMenuW(
                menu,
                MF_STRING,
                CMD_TOGGLE,
                if visible {
                    w!("隐藏挂件")
                } else {
                    w!("显示挂件")
                },
            );
            let _ = AppendMenuW(menu, MF_STRING, CMD_ZERO, w!("归零"));

            let modes = [
                (CMD_DECAY_OFF, DecayMode::Off, "关"),
                (CMD_DECAY_SLOW, DecayMode::Slow, "慢 ×0.95"),
                (CMD_DECAY_STANDARD, DecayMode::Standard, "标准 ×0.85"),
                (CMD_DECAY_FAST, DecayMode::Fast, "快 ×0.70"),
                (CMD_DECAY_STEP, DecayMode::Step, "步进 每5s -1"),
            ];
            for (id, mode, label) in modes {
                let flags = MF_STRING
                    | if decay == mode {
                        MF_CHECKED
                    } else {
                        MENU_ITEM_FLAGS(0)
                    };
                let text: Vec<u16> = label.encode_utf16().chain(std::iter::once(0)).collect();
                let _ = AppendMenuW(decay_menu, flags, id, windows::core::PCWSTR(text.as_ptr()));
            }
            let _ = AppendMenuW(menu, MF_POPUP, decay_menu.0 as usize, w!("冷却速度"));
            let hotkey_flags = MF_STRING
                | if hotkey_ok {
                    MENU_ITEM_FLAGS(0)
                } else {
                    MF_GRAYED
                };
            let _ = AppendMenuW(menu, hotkey_flags, CMD_HOTKEY, w!("快捷键设置…"));
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(menu, MF_STRING, CMD_EXIT, w!("退出"));

            let mut point = POINT::default();
            let _ = GetCursorPos(&mut point);
            let _ = SetForegroundWindow(hwnd);
            let command = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                point.x,
                point.y,
                0,
                hwnd,
                None,
            );
            let _ = DestroyMenu(menu);
            command.0 as usize
        }
    }
}
