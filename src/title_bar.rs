//! 윈도우 제목 표시줄 색을 앱 테마에 맞춘다. 색 지정은 Windows 11부터 지원되고, 그 이전 버전에서는 무시된다.

use std::ffi::c_void;

use eframe::egui;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::Graphics::Dwm::{
    DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute,
};

pub fn apply(frame: &eframe::Frame, visuals: &egui::Visuals) {
    let Ok(handle) = frame.window_handle() else { return };
    let RawWindowHandle::Win32(win32) = handle.as_raw() else { return };
    let hwnd = win32.hwnd.get() as *mut c_void;

    // 최소화/최대화/닫기 버튼 색은 다크 모드 여부로 정해진다.
    let dark_mode: i32 = visuals.dark_mode.into();
    set_attribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE as u32, dark_mode);
    set_attribute(hwnd, DWMWA_CAPTION_COLOR as u32, colorref(visuals.panel_fill));
    set_attribute(hwnd, DWMWA_BORDER_COLOR as u32, colorref(visuals.widgets.noninteractive.bg_stroke.color));
    set_attribute(hwnd, DWMWA_TEXT_COLOR as u32, colorref(visuals.text_color()));
}

fn set_attribute<T>(hwnd: *mut c_void, attribute: u32, value: T) {
    // 실패해도(구버전 윈도우 등) 기본 제목 표시줄을 쓰면 되므로 결과는 무시한다.
    unsafe {
        DwmSetWindowAttribute(hwnd, attribute, &value as *const T as *const c_void, size_of::<T>() as u32);
    }
}

/// COLORREF는 0x00BBGGRR 순서다.
fn colorref(color: egui::Color32) -> u32 {
    u32::from(color.r()) | (u32::from(color.g()) << 8) | (u32::from(color.b()) << 16)
}
