#![windows_subsystem = "windows"]

mod hotkey;
mod settings;
mod tray;
mod window;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, SetForegroundWindow, ShowWindow, SW_SHOW,
};

fn main() {
    window::boot_trace("main() 进入");
    // MCP 边车模式：只跑 stdio 服务，不创建窗口
    if std::env::args().any(|arg| arg == "--mcp") {
        doom_meter::mcp::run();
    }

    let guard = unsafe { CreateMutexW(None, false, w!("Local\\DoomMeterRust")) };
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        if let Ok(hwnd) = unsafe { FindWindowW(w!("DoomMeterRust"), PCWSTR::null()) } {
            unsafe {
                let _ = ShowWindow(hwnd, SW_SHOW);
                let _ = SetForegroundWindow(hwnd);
            }
        }
        return;
    }

    window::run();
    drop(guard);
}
