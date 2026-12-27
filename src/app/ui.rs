//! What the settings and welcome windows share: controls laid out for a DPI, and light or dark
//! colours following the Windows app mode. Light mode is the native look; dark mode paints the
//! parts the standard controls cannot colour themselves (buttons, check boxes, page tabs).

use super::{callback_guard, log, wide, ACCENT};
use crate::tree::{scaled, Rect};
use std::cell::Cell;
use std::thread::LocalKey;
use windows::core::{w, BOOL, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWINDOWATTRIBUTE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows::Win32::UI::Accessibility::{HIGHCONTRASTW, HCF_HIGHCONTRASTON};
use windows::Win32::UI::Controls::{SetWindowTheme, NMCUSTOMDRAW, NMHDR, CDDS_PREPAINT, CDIS_DISABLED, CDIS_FOCUS, CDIS_HOT, CDIS_SELECTED, CDRF_DODEFAULT, CDRF_SKIPDEFAULT, NM_CUSTOMDRAW, TCITEMW, TCIF_TEXT, TCM_GETCURSEL, TCM_GETITEMCOUNT, TCM_GETITEMRECT, TCM_GETITEMW};
use windows::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForMonitor, SystemParametersInfoForDpi, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::*;

/// Colours as `0x00BBGGRR`.
const DARK_WINDOW: u32 = 0x0020_2020;
const DARK_FIELD: u32 = 0x002B_2B2B;
const DARK_BUTTON: u32 = 0x0036_3636;
const DARK_HOT: u32 = 0x0046_4646;
const DARK_PRESSED: u32 = 0x002C_2C2C;
const DARK_BORDER: u32 = 0x0062_6262;
const DARK_TEXT: u32 = 0x00F0_F0F0;
const DARK_HINT: u32 = 0x00A8_A8A8;
const DARK_DISABLED: u32 = 0x0072_7272;
const DARK_PROBLEM: u32 = 0x0078_78FF;
const LIGHT_PROBLEM: u32 = 0x0000_00C0;
const DWMWA_USE_IMMERSIVE_DARK_MODE: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(20);
const EM_SETLIMITTEXT: u32 = 0x00C5;
/// `UISF_HIDEFOCUS`: the keyboard focus frame is hidden until the keyboard is used.
const HIDE_FOCUS: isize = 1;

/// How a label is coloured.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Tone { Normal, Hint, Problem }

/// Whether windows are dark: the app mode is off in Windows' colour settings. High contrast keeps
/// the colours the user chose for it.
pub(super) fn dark_theme(apps_use_light: Option<u32>, high_contrast: bool) -> bool {
    !high_contrast && apps_use_light == Some(0)
}

pub(super) fn system_dark() -> bool {
    #[cfg(test)]
    if let Some(dark) = crate::seam::with(|s| s.dark) { return dark; }
    let mut value = 0u32;
    let mut size = 4u32;
    let read = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"), w!("AppsUseLightTheme"), RRF_RT_REG_DWORD, None, Some((&mut value as *mut u32).cast()), Some(&mut size))
    };
    let mut contrast = HIGHCONTRASTW { cbSize: std::mem::size_of::<HIGHCONTRASTW>() as u32, ..Default::default() };
    let high = unsafe { SystemParametersInfoW(SPI_GETHIGHCONTRAST, contrast.cbSize, Some((&mut contrast as *mut HIGHCONTRASTW).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) }.is_ok()
        && contrast.dwFlags.0 & HCF_HIGHCONTRASTON.0 != 0;
    dark_theme(read.is_ok().then_some(value), high)
}

/// Kept per window: a theme change reaches every window, and each has to see its own old state.
pub(super) fn is_dark(window: HWND) -> bool { unsafe { GetWindowLongPtrW(window, GWLP_USERDATA) != 0 } }

pub(super) fn control(window: HWND, id: usize) -> HWND {
    unsafe { GetDlgItem(Some(window), id as i32).unwrap_or_default() }
}

/// Gives the keyboard focus back to the control that had it when the window was left; without a
/// usable one, `fallback` takes it, so the keys always reach the window.
pub(super) fn restore_focus(window: HWND, last: HWND, fallback: usize) {
    use windows::Win32::UI::Input::KeyboardAndMouse::{IsWindowEnabled, SetFocus};
    unsafe {
        let usable = !last.is_invalid() && IsChild(window, last).as_bool() && IsWindowEnabled(last).as_bool() && IsWindowVisible(last).as_bool();
        let _ = SetFocus(Some(if usable { last } else { control(window, fallback) }));
    }
}

pub(super) fn set_text(window: HWND, id: usize, text: &str) {
    let text = wide(text);
    unsafe { let _ = SetWindowTextW(control(window, id), PCWSTR(text.as_ptr())); }
}

pub(super) fn set_check(window: HWND, id: usize, on: bool) {
    unsafe { SendMessageW(control(window, id), BM_SETCHECK, Some(WPARAM(usize::from(on))), None); }
}

pub(super) fn checked(window: HWND, id: usize) -> bool {
    unsafe { SendMessageW(control(window, id), BM_GETCHECK, None, None).0 == 1 }
}

pub(super) fn text_of(window: HWND, id: usize) -> String {
    let mut buffer = [0u16; 261];
    let len = unsafe { GetWindowTextW(control(window, id), &mut buffer) };
    String::from_utf16_lossy(&buffer[..len.max(0) as usize])
}

/// Creates the standard controls of a window.
pub(super) struct Builder { pub(super) window: HWND }

impl Builder {
    pub(super) fn add(&self, id: usize, class: PCWSTR, text: &str, style: u32, extended: WINDOW_EX_STYLE) {
        let text = wide(text);
        let style = WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_CLIPSIBLINGS.0 | style);
        unsafe {
            let instance = windows::Win32::System::LibraryLoader::GetModuleHandleW(None).ok().map(Into::into);
            if let Err(e) = CreateWindowExW(extended, class, PCWSTR(text.as_ptr()), style, 0, 0, 0, 0, Some(self.window), Some(HMENU(std::ptr::without_provenance_mut(id))), instance, None) {
                log(&format!("could not create a window control: {e}"));
            }
        }
    }

    pub(super) fn button(&self, id: usize, text: &str) {
        self.add(id, w!("BUTTON"), text, WS_TABSTOP.0, WINDOW_EX_STYLE(0));
    }

    pub(super) fn check(&self, id: usize, text: &str) {
        self.add(id, w!("BUTTON"), text, WS_TABSTOP.0 | BS_AUTOCHECKBOX as u32, WINDOW_EX_STYLE(0));
    }

    /// One line, vertically centred.
    pub(super) fn label(&self, id: usize, text: &str) {
        self.add(id, w!("STATIC"), text, 0x0200 | 0x0080, WINDOW_EX_STYLE(0)); // SS_CENTERIMAGE, SS_NOPREFIX
    }

    /// Wrapped text.
    pub(super) fn paragraph(&self, id: usize, text: &str) {
        self.add(id, w!("STATIC"), text, 0x0080, WINDOW_EX_STYLE(0)); // SS_NOPREFIX
    }

    pub(super) fn edit(&self, id: usize, style: u32, limit: usize) {
        self.add(id, w!("EDIT"), "", WS_TABSTOP.0 | ES_AUTOHSCROLL as u32 | style, WS_EX_CLIENTEDGE);
        unsafe { SendMessageW(control(self.window, id), EM_SETLIMITTEXT, Some(WPARAM(limit)), None); }
    }

    pub(super) fn list(&self, id: usize) {
        self.add(id, w!("LISTBOX"), "", WS_TABSTOP.0 | WS_VSCROLL.0 | LBS_NOINTEGRALHEIGHT as u32 | LBS_NOTIFY as u32, WS_EX_CLIENTEDGE);
    }
}

fn message_font(dpi: u32, title: bool) -> HFONT {
    let mut metrics = NONCLIENTMETRICSW { cbSize: std::mem::size_of::<NONCLIENTMETRICSW>() as u32, ..Default::default() };
    let ok = unsafe { SystemParametersInfoForDpi(SPI_GETNONCLIENTMETRICS.0, metrics.cbSize, Some(&mut metrics as *mut _ as *mut _), 0, dpi) }.is_ok();
    if !ok { return HFONT::default(); }
    let mut font = metrics.lfMessageFont;
    if title {
        font.lfHeight = font.lfHeight * 3 / 2;
        font.lfWeight = 600;
    }
    unsafe { CreateFontIndirectW(&font) }
}

/// The fonts a window owns.
#[derive(Clone, Copy)]
pub(super) struct Fonts { normal: HFONT, title: HFONT }

impl Fonts {
    pub(super) const NONE: Fonts = Fonts { normal: HFONT(std::ptr::null_mut()), title: HFONT(std::ptr::null_mut()) };

    fn delete(self) {
        for font in [self.normal, self.title] {
            if !font.is_invalid() { unsafe { let _ = DeleteObject(font.into()); } }
        }
    }
}

/// Moves every control to its place for `dpi` and gives it the matching font; `titles` get the
/// large one.
pub(super) fn arrange(window: HWND, items: impl Iterator<Item = (usize, Rect)>, titles: &[usize], dpi: u32, fonts: &'static LocalKey<Cell<Fonts>>) {
    let new = Fonts { normal: message_font(dpi, false), title: message_font(dpi, true) };
    let old = fonts.with(|f| f.replace(new));
    for (id, r) in items {
        let item = control(window, id);
        let font = if titles.contains(&id) { new.title } else { new.normal };
        unsafe {
            SendMessageW(item, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));
            let _ = SetWindowPos(item, None, r.x, r.y, r.w, r.h, SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }
    old.delete();
}

pub(super) fn release_fonts(fonts: &'static LocalKey<Cell<Fonts>>) {
    fonts.with(|f| f.replace(Fonts::NONE)).delete();
}

/// Outer size of a window with this client size.
pub(super) fn window_size(client: (i32, i32), style: WINDOW_STYLE, dpi: u32) -> (i32, i32) {
    let mut r = RECT { left: 0, top: 0, right: client.0, bottom: client.1 };
    unsafe { let _ = AdjustWindowRectExForDpi(&mut r, style, false, WINDOW_EX_STYLE(0), dpi); }
    (r.right - r.left, r.bottom - r.top)
}

/// Shrinks the scale when a window of `client` size (at 96 DPI) would not fit the work area.
pub(super) fn fitting_dpi(dpi: u32, work: Rect, client: (i32, i32)) -> u32 {
    let fit_w = i64::from(work.w - 16) * 96 / i64::from(client.0);
    let fit_h = i64::from(work.h - 48) * 96 / i64::from(client.1);
    dpi.min(fit_w.min(fit_h).clamp(72, 960) as u32)
}

/// Work area and DPI of the monitor under the cursor.
pub(super) fn cursor_monitor() -> (Rect, u32) {
    unsafe {
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let monitor = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(monitor, &mut info);
        let (mut x, mut y) = (96u32, 96u32);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y);
        let r = info.rcWork;
        (Rect::new(r.left, r.top, r.right - r.left, r.bottom - r.top), x)
    }
}

fn class_of(window: HWND) -> String {
    let mut class = [0u16; 32];
    let len = unsafe { GetClassNameW(window, &mut class) }.max(0) as usize;
    String::from_utf16_lossy(&class[..len]).to_lowercase()
}

/// Switches a window, its title bar and its controls to dark or light.
pub(super) fn apply_theme(window: HWND, dark: bool) {
    unsafe { SetWindowLongPtrW(window, GWLP_USERDATA, isize::from(dark)); }
    unsafe extern "system" fn visit(child: HWND, lp: LPARAM) -> BOOL {
        callback_guard(|| {
            let dark = lp.0 != 0;
            let class = class_of(child);
            let theme = match class.as_str() { "edit" => w!("DarkMode_CFD"), _ => w!("DarkMode_Explorer") };
            unsafe {
                let _ = SetWindowTheme(child, if dark { theme } else { PCWSTR::null() }, PCWSTR::null());
                if class == "systabcontrol32" { let _ = SetWindowSubclass(child, Some(tab_proc), 1, 0); }
            }
            BOOL(1)
        })
    }
    unsafe {
        let value = BOOL::from(dark);
        let _ = DwmSetWindowAttribute(window, DWMWA_USE_IMMERSIVE_DARK_MODE, (&value as *const BOOL).cast(), 4);
        let _ = EnumChildWindows(Some(window), Some(visit), LPARAM(isize::from(dark)));
        // Repaints the title bar as well.
        let _ = SetWindowPos(window, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        let _ = RedrawWindow(Some(window), None, None, RDW_INVALIDATE | RDW_ERASE | RDW_FRAME | RDW_ALLCHILDREN);
    }
}

/// Fills with the DC's stock brush: no GDI object to keep or leak.
fn brush(dc: HDC, color: u32) -> HBRUSH {
    unsafe {
        SetDCBrushColor(dc, COLORREF(color));
        HBRUSH(GetStockObject(DC_BRUSH).0)
    }
}

fn fill(dc: HDC, r: &RECT, color: u32) {
    unsafe { FillRect(dc, r, brush(dc, color)); }
}

fn frame(dc: HDC, r: &RECT, color: u32, width: i32) {
    for side in [
        RECT { bottom: r.top + width, ..*r },
        RECT { top: r.bottom - width, ..*r },
        RECT { right: r.left + width, ..*r },
        RECT { left: r.right - width, ..*r },
    ] {
        fill(dc, &side, color);
    }
}

/// Colour and theme messages of a themed window; `None` leaves the message to the window.
pub(super) fn theme_message(window: HWND, msg: u32, wp: WPARAM, lp: LPARAM, tone: impl Fn(usize) -> Tone) -> Option<LRESULT> {
    let dark = is_dark(window);
    match msg {
        WM_ERASEBKGND => {
            let dc = HDC(wp.0 as *mut _);
            let mut r = RECT::default();
            unsafe { let _ = GetClientRect(window, &mut r); }
            fill(dc, &r, if dark { DARK_WINDOW } else { unsafe { GetSysColor(COLOR_WINDOW) } });
            Some(LRESULT(1))
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => unsafe {
            let field = msg == WM_CTLCOLOREDIT || msg == WM_CTLCOLORLISTBOX;
            // Light fields keep their native colours.
            if field && !dark { return None; }
            let dc = HDC(wp.0 as *mut _);
            let id = GetDlgCtrlID(HWND(lp.0 as *mut _)) as usize;
            let color = match (tone(id), dark) {
                (Tone::Problem, true) => DARK_PROBLEM,
                (Tone::Problem, false) => LIGHT_PROBLEM,
                (Tone::Hint, true) => DARK_HINT,
                (Tone::Hint, false) => GetSysColor(COLOR_GRAYTEXT),
                (Tone::Normal, true) => DARK_TEXT,
                (Tone::Normal, false) => GetSysColor(COLOR_WINDOWTEXT),
            };
            SetTextColor(dc, COLORREF(color));
            let back = if field { DARK_FIELD } else if dark { DARK_WINDOW } else { GetSysColor(COLOR_WINDOW) };
            SetBkColor(dc, COLORREF(back));
            if !field { SetBkMode(dc, TRANSPARENT); }
            Some(LRESULT(brush(dc, back).0 as isize))
        },
        WM_NOTIFY if dark => {
            let header = unsafe { &*(lp.0 as *const NMHDR) };
            if header.code != NM_CUSTOMDRAW || class_of(header.hwndFrom) != "button" { return None; }
            let draw = unsafe { &*(lp.0 as *const NMCUSTOMDRAW) };
            if draw.dwDrawStage != CDDS_PREPAINT { return Some(LRESULT(CDRF_DODEFAULT as isize)); }
            draw_button(draw);
            Some(LRESULT(CDRF_SKIPDEFAULT as isize))
        }
        WM_SETTINGCHANGE | WM_SYSCOLORCHANGE | WM_THEMECHANGED => {
            let now = system_dark();
            if now != dark { apply_theme(window, now); }
            None
        }
        _ => None,
    }
}

fn draw_button(draw: &NMCUSTOMDRAW) {
    let (button, dc, rc, state) = (draw.hdr.hwndFrom, draw.hdc, draw.rc, draw.uItemState);
    let style = unsafe { GetWindowLongW(button, GWL_STYLE) };
    let check = style & 0xF == BS_AUTOCHECKBOX;
    let disabled = state.0 & CDIS_DISABLED.0 != 0;
    let hidden_focus = unsafe { SendMessageW(button, WM_QUERYUISTATE, None, None).0 } & HIDE_FOCUS != 0;
    let focused = state.0 & CDIS_FOCUS.0 != 0 && !hidden_focus;
    let face = if disabled { DARK_WINDOW } else if state.0 & CDIS_SELECTED.0 != 0 { DARK_PRESSED } else if state.0 & CDIS_HOT.0 != 0 { DARK_HOT } else { DARK_BUTTON };
    let mut label = [0u16; 128];
    let len = unsafe { GetWindowTextW(button, &mut label) }.max(0) as usize;
    let height = rc.bottom - rc.top;
    unsafe {
        let font = SendMessageW(button, WM_GETFONT, None, None).0;
        if font != 0 { SelectObject(dc, HGDIOBJ(font as *mut _)); }
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, COLORREF(if disabled { DARK_DISABLED } else { DARK_TEXT }));
        fill(dc, &rc, DARK_WINDOW);
        let mut text = RECT::default();
        text.clone_from(&rc);
        if check {
            let mut metrics = TEXTMETRICW::default();
            let _ = GetTextMetricsW(dc, &mut metrics);
            let side = (metrics.tmHeight * 9 / 10).min(height);
            let top = rc.top + (height - side) / 2;
            let square = RECT { left: rc.left, top, right: rc.left + side, bottom: top + side };
            let on = SendMessageW(button, BM_GETCHECK, None, None).0 == 1;
            fill(dc, &square, if on && !disabled { ACCENT } else { face });
            frame(dc, &square, if on && !disabled { ACCENT } else if disabled { DARK_DISABLED } else { DARK_BORDER }, 1);
            if on {
                let pen = CreatePen(PS_SOLID, (side / 8).max(1), COLORREF(if disabled { DARK_DISABLED } else { 0x00FF_FFFF }));
                let old = SelectObject(dc, pen.into());
                let _ = MoveToEx(dc, square.left + side / 5, square.top + side / 2, None);
                let _ = LineTo(dc, square.left + side * 2 / 5, square.top + side * 7 / 10);
                let _ = LineTo(dc, square.left + side * 4 / 5, square.top + side * 3 / 10);
                SelectObject(dc, old);
                let _ = DeleteObject(pen.into());
            }
            text.left = square.right + side / 2;
            DrawTextW(dc, &mut label[..len], &mut text, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
            if focused {
                let mut measured = text;
                DrawTextW(dc, &mut label[..len], &mut measured, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
                let mid = rc.top + height / 2;
                let half = (measured.bottom - measured.top) / 2 + 1;
                frame(dc, &RECT { left: text.left - 2, top: mid - half, right: measured.right + 2, bottom: mid + half }, ACCENT, 1);
            }
        } else {
            fill(dc, &rc, face);
            frame(dc, &rc, if focused { ACCENT } else { DARK_BORDER }, if focused { 2 } else { 1 });
            DrawTextW(dc, &mut label[..len], &mut text, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
        }
    }
}

/// The page tabs have no dark theme of their own, so their row is painted here.
unsafe extern "system" fn tab_proc(tabs: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _id: usize, _data: usize) -> LRESULT {
    callback_guard(|| {
        if unsafe { GetParent(tabs) }.is_ok_and(is_dark) {
            match msg {
                WM_ERASEBKGND => return LRESULT(1),
                WM_PAINT => { paint_tabs(tabs); return LRESULT(0); }
                WM_PRINTCLIENT => { draw_tabs(tabs, HDC(wp.0 as *mut _)); return LRESULT(0); }
                _ => {}
            }
        }
        unsafe { DefSubclassProc(tabs, msg, wp, lp) }
    })
}

fn paint_tabs(tabs: HWND) {
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let dc = BeginPaint(tabs, &mut ps);
        draw_tabs(tabs, dc);
        let _ = EndPaint(tabs, &ps);
    }
}

fn draw_tabs(tabs: HWND, dc: HDC) {
    unsafe {
        let mut all = RECT::default();
        let _ = GetClientRect(tabs, &mut all);
        fill(dc, &all, DARK_WINDOW);
        fill(dc, &RECT { top: all.bottom - 1, ..all }, DARK_BORDER);
        let font = SendMessageW(tabs, WM_GETFONT, None, None).0;
        if font != 0 { SelectObject(dc, HGDIOBJ(font as *mut _)); }
        SetBkMode(dc, TRANSPARENT);
        let selected = SendMessageW(tabs, TCM_GETCURSEL, None, None).0;
        let focused = windows::Win32::UI::Input::KeyboardAndMouse::GetFocus() == tabs;
        for i in 0..SendMessageW(tabs, TCM_GETITEMCOUNT, None, None).0 {
            let mut r = RECT::default();
            SendMessageW(tabs, TCM_GETITEMRECT, Some(WPARAM(i as usize)), Some(LPARAM(&mut r as *mut _ as isize)));
            let mut label = [0u16; 32];
            let mut item = TCITEMW { mask: TCIF_TEXT, pszText: windows::core::PWSTR(label.as_mut_ptr()), cchTextMax: 32, ..Default::default() };
            SendMessageW(tabs, TCM_GETITEMW, Some(WPARAM(i as usize)), Some(LPARAM(&mut item as *mut _ as isize)));
            let len = label.iter().position(|&c| c == 0).unwrap_or(0);
            let on = i == selected;
            SetTextColor(dc, COLORREF(if on { DARK_TEXT } else { DARK_HINT }));
            DrawTextW(dc, &mut label[..len], &mut r, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
            if on {
                fill(dc, &RECT { top: all.bottom - 3, bottom: all.bottom, ..r }, ACCENT);
                if focused { frame(dc, &r, ACCENT, 1); }
            }
        }
    }
}

/// Scales a rectangle given for 96 DPI.
pub(super) fn at(dpi: u32, x: i32, y: i32, w: i32, h: i32) -> Rect {
    Rect::new(scaled(x, dpi), scaled(y, dpi), scaled(w, dpi), scaled(h, dpi))
}
