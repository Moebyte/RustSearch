//! Pure Win32 + DWM Fluent 2 File Dialog Bottom Docked Bar (ZERO WebView2 RAM!).
//! Features Listary-style mode tabs right in the native bar:
//!   [资源管理器] | [★ 收藏夹] | [🕒 最近]  +  [🔍 搜全盘 (Ctrl+F)]
//! Clicking any folder card switches the dialog immediately without stealing focus.

use std::cell::RefCell;
use std::path::PathBuf;

use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreatePen,
    CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW, EndPaint, FillRect, GetMonitorInfoW,
    InvalidateRect, LineTo, MonitorFromWindow, MoveToEx, RoundRect, SelectObject, SetBkMode,
    SetTextColor, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE,
    DT_VCENTER, MONITORINFO, MONITOR_DEFAULTTONEAREST, PAINTSTRUCT, PS_SOLID, SRCCOPY, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GetClientRect, LoadCursorW, PostMessageW, RegisterClassW,
    SetCursor, SetWindowPos, ShowWindow, HWND_TOPMOST, IDC_HAND, MA_NOACTIVATE, SWP_NOACTIVATE,
    SW_HIDE, SW_SHOWNOACTIVATE, WM_ERASEBKGND, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE,
    WM_PAINT, WM_SETCURSOR, WNDCLASSW, WS_CLIPCHILDREN, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};

use crate::actions::get_clipboard_valid_path;
use crate::config::FavoriteItem;
use crate::dialog::{get_visible_window_rect, switch_file_dialog_dir, switch_file_dialog_to_file};
use crate::explorer::{get_explorer_tabs, ExplorerTab};
use crate::theme;

const WM_MOUSELEAVE: u32 = 0x02A3;
const MAX_VISIBLE_ROWS: usize = 6;
const HEADER_DIP: i32 = 38;
const ROW_DIP: i32 = 40;
const PADDING_DIP: i32 = 6;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum DockTabMode {
    #[default]
    Explorer,
    Favorites,
    Recent,
}

#[derive(Clone)]
struct DockEntry {
    title: String,
    subtitle: String,
    path: PathBuf,
    is_dir: bool,
    badge: String,
    accent: bool,
}

#[inline]
fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF((r as u32) | ((g as u32) << 8) | ((b as u32) << 16))
}

#[derive(Default)]
struct DockState {
    hwnd: HWND,
    daemon_hwnd: HWND,
    wm_open_dialog_search: u32,
    tracked_dialog: Option<(HWND, HWND)>,
    mode: DockTabMode,
    clipboard_path: Option<(PathBuf, bool)>,
    explorer_tabs: Vec<ExplorerTab>,
    favorites: Vec<FavoriteItem>,
    recent_dirs: Vec<PathBuf>,
    hovered_row: Option<usize>,
    hovered_hdr_btn: Option<u8>, // 0=Explorer, 1=Fav, 2=Recent, 3=Search
    tracking_mouse: bool,
    visible: bool,
    is_dark: bool,
}

impl DockState {
    fn active_entries(&self) -> Vec<DockEntry> {
        match self.mode {
            DockTabMode::Explorer => {
                let mut list = Vec::new();
                if let Some((ref cp, is_dir)) = self.clipboard_path {
                    let title_name = cp
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| cp.to_string_lossy().into_owned());
                    let sub = cp
                        .parent()
                        .map(|d| d.to_string_lossy().into_owned())
                        .unwrap_or_else(|| cp.to_string_lossy().into_owned());
                    list.push(DockEntry {
                        title: format!("📋 {title_name} (剪贴板)"),
                        subtitle: sub,
                        path: cp.clone(),
                        is_dir,
                        badge: "Ctrl+G".into(),
                        accent: true,
                    });
                }
                let has_clip = !list.is_empty();
                for (idx, t) in self.explorer_tabs.iter().enumerate() {
                    if list.len() >= MAX_VISIBLE_ROWS {
                        break;
                    }
                    let is_first = !has_clip && idx == 0;
                    list.push(DockEntry {
                        title: if t.is_active_tab {
                            format!("{} ({})", t.folder_name(), t.app_label)
                        } else {
                            format!("{} (后台标签)", t.folder_name())
                        },
                        subtitle: {
                            let p = t.parent_display();
                            if p.is_empty() {
                                t.path.to_string_lossy().into_owned()
                            } else {
                                p
                            }
                        },
                        path: t.path.clone(),
                        is_dir: true,
                        badge: if is_first {
                            "Ctrl+G".into()
                        } else {
                            format!("#{}", list.len() + 1)
                        },
                        accent: is_first,
                    });
                }
                list
            }
            DockTabMode::Favorites => self
                .favorites
                .iter()
                .take(MAX_VISIBLE_ROWS)
                .map(|f| {
                    let p = PathBuf::from(&f.path);
                    let sub = p
                        .parent()
                        .map(|d| d.to_string_lossy().into_owned())
                        .unwrap_or_else(|| f.path.clone());
                    DockEntry {
                        title: f.name.clone(),
                        subtitle: sub,
                        path: p,
                        is_dir: f.is_dir,
                        badge: "★".into(),
                        accent: false,
                    }
                })
                .collect(),
            DockTabMode::Recent => self
                .recent_dirs
                .iter()
                .take(MAX_VISIBLE_ROWS)
                .map(|p| {
                    let title = p
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| p.to_string_lossy().into_owned());
                    let sub = p
                        .parent()
                        .map(|d| d.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    DockEntry {
                        title,
                        subtitle: sub,
                        path: p.clone(),
                        is_dir: true,
                        badge: "最近".into(),
                        accent: false,
                    }
                })
                .collect(),
        }
    }
}

thread_local! {
    static STATE: RefCell<DockState> = RefCell::new(DockState::default());
}

pub fn create(daemon_hwnd: HWND, wm_open_dialog_search: u32) -> windows::core::Result<HWND> {
    let hinstance = unsafe { GetModuleHandleW(None)? };
    let class_name = w!("RustSearchDockBar");

    let wc = WNDCLASSW {
        lpfnWndProc: Some(wnd_proc),
        hInstance: hinstance.into(),
        lpszClassName: class_name,
        ..Default::default()
    };
    unsafe {
        RegisterClassW(&wc);
    }

    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            class_name,
            w!("RustSearch Dock"),
            WS_POPUP | WS_CLIPCHILDREN,
            0,
            0,
            480,
            140,
            None,
            None,
            hinstance,
            None,
        )?
    };

    let pref = DWMWCP_ROUND;
    let _ = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &pref as *const _ as *const _,
            std::mem::size_of_val(&pref) as u32,
        )
    };

    STATE.with(|s| {
        let mut st = s.borrow_mut();
        st.hwnd = hwnd;
        st.daemon_hwnd = daemon_hwnd;
        st.wm_open_dialog_search = wm_open_dialog_search;
    });

    Ok(hwnd)
}

pub fn hwnd() -> HWND {
    STATE.with(|s| s.borrow().hwnd)
}

pub fn tracked_dialog() -> Option<(HWND, HWND)> {
    STATE.with(|s| s.borrow().tracked_dialog)
}

pub fn attach_to_dialog(
    dialog_hwnd: HWND,
    edit_hwnd: HWND,
    theme_pref: &str,
    favorites: Vec<FavoriteItem>,
    recent_dirs: Vec<PathBuf>,
    clipboard_path: Option<(PathBuf, bool)>,
) {
    let tabs = get_explorer_tabs().unwrap_or_default();
    let sys = theme::get_system_theme();
    let is_dark = theme_pref == "dark" || (theme_pref == "system" && sys.is_dark);

    let bar_hwnd = STATE.with(|s| {
        let mut st = s.borrow_mut();
        st.tracked_dialog = Some((dialog_hwnd, edit_hwnd));
        st.clipboard_path = clipboard_path;
        st.explorer_tabs = tabs;
        st.favorites = favorites;
        st.recent_dirs = recent_dirs;
        st.mode = DockTabMode::Explorer;
        st.hovered_row = None;
        st.hovered_hdr_btn = None;
        st.visible = true;
        st.is_dark = is_dark;
        st.hwnd
    });

    if bar_hwnd.0.is_null() {
        return;
    }

    let border = if is_dark {
        rgb(66, 70, 82)
    } else {
        rgb(208, 213, 224)
    };
    let _ = unsafe {
        DwmSetWindowAttribute(
            bar_hwnd,
            DWMWA_BORDER_COLOR,
            &border as *const _ as *const _,
            std::mem::size_of_val(&border) as u32,
        )
    };

    reposition();
    unsafe {
        let _ = ShowWindow(bar_hwnd, SW_SHOWNOACTIVATE);
        let _ = InvalidateRect(bar_hwnd, None, false);
    }
}

pub fn reposition() {
    let (bar_hwnd, dialog_hwnd, row_count, visible) = STATE.with(|s| {
        let st = s.borrow();
        let count = st.active_entries().len();
        (
            st.hwnd,
            st.tracked_dialog.map(|(d, _)| d),
            count,
            st.visible,
        )
    });

    if !visible || bar_hwnd.0.is_null() {
        return;
    }
    let Some(dialog_hwnd) = dialog_hwnd else {
        return;
    };
    let Some(dlg_rect) = get_visible_window_rect(dialog_hwnd) else {
        return;
    };

    let dpi = get_dpi(dialog_hwnd);
    let scale = |dip: i32| (dip * dpi) / 96;

    let dlg_w = dlg_rect.right - dlg_rect.left;
    let width = dlg_w.clamp(scale(450), scale(650));
    let rows = row_count.max(1) as i32;
    let height = scale(HEADER_DIP) + rows * scale(ROW_DIP) + scale(PADDING_DIP * 2);

    let mut x = dlg_rect.left + (dlg_w - width) / 2;
    let mut y = dlg_rect.bottom + scale(6);

    unsafe {
        let hmon = MonitorFromWindow(dialog_hwnd, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(hmon, &mut mi).as_bool() {
            let work = mi.rcWork;
            if y + height > work.bottom {
                y = (dlg_rect.top - height - scale(6)).max(work.top);
            }
            x = x.clamp(work.left, (work.right - width).max(work.left));
        }
    }

    unsafe {
        let _ = SetWindowPos(bar_hwnd, HWND_TOPMOST, x, y, width, height, SWP_NOACTIVATE);
        let _ = InvalidateRect(bar_hwnd, None, false);
    }
}

pub fn hide() {
    let bar_hwnd = STATE.with(|s| {
        let mut st = s.borrow_mut();
        st.tracked_dialog = None;
        st.hovered_row = None;
        st.hovered_hdr_btn = None;
        st.visible = false;
        st.hwnd
    });
    if !bar_hwnd.0.is_null() {
        unsafe {
            let _ = ShowWindow(bar_hwnd, SW_HIDE);
        }
    }
}

/// 响应系统 WM_SETTINGCHANGE 主题切换，立即刷新原生浮窗的浅色/深色配色。
pub fn refresh_theme(theme_pref: &str) {
    let sys = theme::get_system_theme();
    let is_dark = theme_pref == "dark" || (theme_pref == "system" && sys.is_dark);
    let (bar_hwnd, visible) = STATE.with(|s| {
        let mut st = s.borrow_mut();
        st.is_dark = is_dark;
        (st.hwnd, st.visible)
    });
    if !bar_hwnd.0.is_null() {
        let border = if is_dark {
            rgb(66, 70, 82)
        } else {
            rgb(208, 213, 224)
        };
        let _ = unsafe {
            DwmSetWindowAttribute(
                bar_hwnd,
                DWMWA_BORDER_COLOR,
                &border as *const _ as *const _,
                std::mem::size_of_val(&border) as u32,
            )
        };
        if visible {
            unsafe {
                let _ = InvalidateRect(bar_hwnd, None, false);
            }
        }
    }
}

pub fn trigger_quick_switch_default() {
    let Some((dlg, edit)) = tracked_dialog() else {
        return;
    };
    let clip = get_clipboard_valid_path();
    let tabs = get_explorer_tabs().unwrap_or_default();

    STATE.with(|s| {
        let mut st = s.borrow_mut();
        st.clipboard_path = clip.clone();
        st.explorer_tabs = tabs.clone();
    });
    reposition();

    // 优先跳转到剪贴板中的有效路径，其次跳转到最近激活的资源管理器目录
    if let Some((cp, is_dir)) = clip {
        if is_dir {
            let _ = switch_file_dialog_dir(dlg, edit, &cp);
        } else if let Some(parent) = cp.parent() {
            let _ = switch_file_dialog_dir(dlg, edit, parent);
        }
        return;
    }

    let target = tabs
        .iter()
        .find(|t| t.is_active_tab)
        .or_else(|| tabs.first())
        .cloned();
    if let Some(target) = target {
        let _ = switch_file_dialog_dir(dlg, edit, &target.path);
    }
}

fn get_dpi(hwnd: HWND) -> i32 {
    let d = unsafe { GetDpiForWindow(hwnd) };
    if d == 0 { 96 } else { d as i32 }
}

fn header_button_rects(w: i32, dpi: i32) -> [RECT; 4] {
    let scale = |dip: i32| (dip * dpi) / 96;
    let top = scale(6);
    let bottom = scale(HEADER_DIP - 6);
    let b0 = RECT {
        left: scale(8),
        top,
        right: scale(96),
        bottom,
    };
    let b1 = RECT {
        left: scale(100),
        top,
        right: scale(170),
        bottom,
    };
    let b2 = RECT {
        left: scale(174),
        top,
        right: scale(234),
        bottom,
    };
    let b3 = RECT {
        left: (w - scale(142)).max(scale(242)),
        top,
        right: w - scale(8),
        bottom,
    };
    [b0, b1, b2, b3]
}

fn header_btn_at(hwnd: HWND, x: i32, y: i32) -> Option<u8> {
    let mut rc = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut rc);
    }
    let dpi = get_dpi(hwnd);
    if y >= (HEADER_DIP * dpi) / 96 {
        return None;
    }
    let rects = header_button_rects(rc.right - rc.left, dpi);
    for (i, r) in rects.iter().enumerate() {
        if x >= r.left && x <= r.right && y >= r.top && y <= r.bottom {
            return Some(i as u8);
        }
    }
    None
}

fn row_index_at(hwnd: HWND, y: i32) -> Option<usize> {
    let dpi = get_dpi(hwnd);
    let scale = |dip: i32| (dip * dpi) / 96;
    let top_y = scale(HEADER_DIP) + scale(PADDING_DIP);
    if y < top_y {
        return None;
    }
    let idx = ((y - top_y) / scale(ROW_DIP)) as usize;
    STATE.with(|s| {
        let count = s.borrow().active_entries().len();
        if idx < count { Some(idx) } else { None }
    })
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_ERASEBKGND => LRESULT(1),
        WM_SETCURSOR => {
            if let Ok(cursor) = LoadCursorW(None, IDC_HAND) {
                SetCursor(cursor);
            }
            LRESULT(1)
        }
        WM_MOUSEMOVE => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let hdr_btn = header_btn_at(hwnd, x, y);
            let hovered = if hdr_btn.is_some() {
                None
            } else {
                row_index_at(hwnd, y)
            };

            let need_redraw = STATE.with(|s| {
                let mut st = s.borrow_mut();
                if !st.tracking_mouse {
                    st.tracking_mouse = true;
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    let _ = TrackMouseEvent(&mut tme);
                }
                if st.hovered_row != hovered || st.hovered_hdr_btn != hdr_btn {
                    st.hovered_row = hovered;
                    st.hovered_hdr_btn = hdr_btn;
                    true
                } else {
                    false
                }
            });
            if need_redraw {
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            STATE.with(|s| {
                let mut st = s.borrow_mut();
                st.tracking_mouse = false;
                st.hovered_row = None;
                st.hovered_hdr_btn = None;
            });
            let _ = InvalidateRect(hwnd, None, false);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;

            if let Some(btn) = header_btn_at(hwnd, x, y) {
                match btn {
                    0 => {
                        STATE.with(|s| s.borrow_mut().mode = DockTabMode::Explorer);
                        reposition();
                    }
                    1 => {
                        STATE.with(|s| s.borrow_mut().mode = DockTabMode::Favorites);
                        reposition();
                    }
                    2 => {
                        STATE.with(|s| s.borrow_mut().mode = DockTabMode::Recent);
                        reposition();
                    }
                    3 => {
                        let (dhwnd, wmsg) = STATE.with(|s| {
                            let st = s.borrow();
                            (st.daemon_hwnd, st.wm_open_dialog_search)
                        });
                        if !dhwnd.0.is_null() && wmsg != 0 {
                            let _ = PostMessageW(dhwnd, wmsg, WPARAM(0), LPARAM(0));
                        }
                    }
                    _ => {}
                }
                return LRESULT(0);
            }

            if let Some(idx) = row_index_at(hwnd, y) {
                let action = STATE.with(|s| {
                    let st = s.borrow();
                    let dlg = st.tracked_dialog?;
                    let item = st.active_entries().get(idx)?.clone();
                    Some((dlg, item))
                });
                if let Some(((dlg, edit), item)) = action {
                    if item.is_dir {
                        let _ = switch_file_dialog_dir(dlg, edit, &item.path);
                    } else {
                        let _ = switch_file_dialog_to_file(dlg, edit, &item.path);
                    }
                }
            }
            LRESULT(0)
        }
        WM_PAINT => {
            paint_dock(hwnd);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn paint_dock(hwnd: HWND) {
    let (entries, mode, hovered_row, hovered_hdr_btn, is_dark) = STATE.with(|s| {
        let st = s.borrow();
        (
            st.active_entries(),
            st.mode,
            st.hovered_row,
            st.hovered_hdr_btn,
            st.is_dark,
        )
    });

    let mut ps = PAINTSTRUCT::default();
    let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
    if hdc.is_invalid() {
        return;
    }

    let mut rc = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut rc);
    }
    let w = (rc.right - rc.left).max(1);
    let h = (rc.bottom - rc.top).max(1);
    let dpi = get_dpi(hwnd);
    let scale = |dip: i32| (dip * dpi) / 96;

    let (
        bg_col,
        hdr_col,
        sep_col,
        hov_bg,
        hov_bd,
        txt_main,
        txt_sub,
        accent,
        pill_bg,
        pill_bd,
    ) = if is_dark {
        (
            rgb(30, 32, 38),
            rgb(37, 40, 48),
            rgb(52, 56, 68),
            rgb(48, 58, 78),
            rgb(72, 104, 152),
            rgb(242, 244, 248),
            rgb(154, 162, 176),
            rgb(96, 176, 255),
            rgb(48, 52, 62),
            rgb(66, 72, 86),
        )
    } else {
        (
            rgb(249, 250, 252),
            rgb(242, 245, 250),
            rgb(226, 230, 238),
            rgb(232, 241, 253),
            rgb(192, 218, 250),
            rgb(24, 24, 27),
            rgb(108, 116, 128),
            rgb(37, 99, 235),
            rgb(235, 238, 244),
            rgb(212, 218, 230),
        )
    };

    unsafe {
        let mem_dc = CreateCompatibleDC(hdc);
        let bmp = CreateCompatibleBitmap(hdc, w, h);
        let old_bmp = SelectObject(mem_dc, bmp);

        let bg_brush = CreateSolidBrush(bg_col);
        FillRect(mem_dc, &rc, bg_brush);
        let _ = DeleteObject(bg_brush);

        let header_h = scale(HEADER_DIP);
        let header_rc = RECT {
            left: 0,
            top: 0,
            right: w,
            bottom: header_h,
        };
        let header_brush = CreateSolidBrush(hdr_col);
        FillRect(mem_dc, &header_rc, header_brush);
        let _ = DeleteObject(header_brush);

        let sep_pen = CreatePen(PS_SOLID, 1, sep_col);
        let op = SelectObject(mem_dc, sep_pen);
        let _ = MoveToEx(mem_dc, 0, header_h - 1, None);
        let _ = LineTo(mem_dc, w, header_h - 1);
        SelectObject(mem_dc, op);
        let _ = DeleteObject(sep_pen);

        let font_title = create_ui_font(scale(14), 600);
        let font_small = create_ui_font(scale(12), 400);
        let font_badge = create_ui_font(scale(11), 600);
        let _ = SetBkMode(mem_dc, TRANSPARENT);
        let old_font = SelectObject(mem_dc, font_badge);

        // 顶部 Win11 Segmented Tab 按钮：[资源管理器] [★ 收藏] [最近]  +  [🔍 搜全盘 Ctrl+F]
        let btn_rects = header_button_rects(w, dpi);
        let labels = ["资源管理器", "★ 收藏夹", "最近", "🔍 搜全盘 Ctrl+F"];
        for (i, r) in btn_rects.iter().enumerate() {
            let active = (i == 0 && mode == DockTabMode::Explorer)
                || (i == 1 && mode == DockTabMode::Favorites)
                || (i == 2 && mode == DockTabMode::Recent);
            let hovered = hovered_hdr_btn == Some(i as u8);
            let is_search_btn = i == 3;

            if active || hovered || is_search_btn {
                let b_bg = if is_search_btn {
                    if hovered { accent } else { hov_bg }
                } else if active {
                    hov_bg
                } else {
                    pill_bg
                };
                let b_bd = if is_search_btn || active { hov_bd } else { pill_bd };
                let br = CreateSolidBrush(b_bg);
                let pn = CreatePen(PS_SOLID, 1, b_bd);
                let ob = SelectObject(mem_dc, br);
                let op = SelectObject(mem_dc, pn);
                let _ = RoundRect(mem_dc, r.left, r.top, r.right, r.bottom, scale(7), scale(7));
                SelectObject(mem_dc, ob);
                SelectObject(mem_dc, op);
                let _ = DeleteObject(br);
                let _ = DeleteObject(pn);
            }

            let tcol = if is_search_btn && hovered {
                rgb(255, 255, 255)
            } else if active || is_search_btn {
                accent
            } else {
                txt_sub
            };
            SetTextColor(mem_dc, tcol);
            let mut tr = *r;
            draw_text(mem_dc, labels[i], &mut tr, DT_CENTER);
        }

        let pad = scale(PADDING_DIP);
        let row_h = scale(ROW_DIP);

        if entries.is_empty() {
            SelectObject(mem_dc, font_small);
            SetTextColor(mem_dc, txt_sub);
            let mut empty_rc = RECT {
                left: scale(14),
                top: header_h + pad,
                right: w - scale(14),
                bottom: header_h + pad + row_h,
            };
            let msg = match mode {
                DockTabMode::Explorer => "未检测到打开的资源管理器窗口（点右上角或 Ctrl+F 搜全盘）",
                DockTabMode::Favorites => "还没有收藏项（双击 Ctrl 搜索结果按 → 可一键加入收藏夹）",
                DockTabMode::Recent => "暂无最近打开的目录记录",
            };
            draw_text(mem_dc, msg, &mut empty_rc, DT_LEFT);
        } else {
            for (idx, item) in entries.iter().enumerate() {
                let top = header_h + pad + (idx as i32) * row_h;
                let bottom = top + row_h;

                if hovered_row == Some(idx) {
                    let hb = CreateSolidBrush(hov_bg);
                    let hp = CreatePen(PS_SOLID, 1, hov_bd);
                    let ob = SelectObject(mem_dc, hb);
                    let op = SelectObject(mem_dc, hp);
                    let _ = RoundRect(
                        mem_dc,
                        scale(6),
                        top + scale(2),
                        w - scale(6),
                        bottom - scale(2),
                        scale(8),
                        scale(8),
                    );
                    SelectObject(mem_dc, ob);
                    SelectObject(mem_dc, op);
                    let _ = DeleteObject(hb);
                    let _ = DeleteObject(hp);
                }

                // Win11 Fluent 2 左侧 3px 圆角 Accent 指示条
                if item.accent || hovered_row == Some(idx) {
                    let ab = CreateSolidBrush(accent);
                    let ap = CreatePen(PS_SOLID, 1, accent);
                    let ob = SelectObject(mem_dc, ab);
                    let op = SelectObject(mem_dc, ap);
                    let _ = RoundRect(
                        mem_dc,
                        scale(9),
                        top + scale(10),
                        scale(12),
                        bottom - scale(10),
                        scale(2),
                        scale(2),
                    );
                    SelectObject(mem_dc, ob);
                    SelectObject(mem_dc, op);
                    let _ = DeleteObject(ab);
                    let _ = DeleteObject(ap);
                }

                draw_folder_icon(mem_dc, scale(19), top + scale(12), scale(16));

                let badge_w = scale(54);
                let text_left = scale(43);
                let text_right = w - badge_w - scale(16);

                SelectObject(mem_dc, font_title);
                SetTextColor(mem_dc, txt_main);
                let mut name_rc = RECT {
                    left: text_left,
                    top: top + scale(4),
                    right: text_right,
                    bottom: top + scale(21),
                };
                draw_text(mem_dc, &item.title, &mut name_rc, DT_LEFT);

                SelectObject(mem_dc, font_small);
                SetTextColor(mem_dc, txt_sub);
                let mut path_rc = RECT {
                    left: text_left,
                    top: top + scale(20),
                    right: text_right,
                    bottom: bottom - scale(3),
                };
                draw_text(mem_dc, &item.subtitle, &mut path_rc, DT_LEFT);

                let badge_rc = RECT {
                    left: w - badge_w - scale(10),
                    top: top + scale(10),
                    right: w - scale(10),
                    bottom: bottom - scale(10),
                };
                let pb = CreateSolidBrush(if item.accent { hov_bg } else { pill_bg });
                let pp = CreatePen(PS_SOLID, 1, if item.accent { hov_bd } else { pill_bd });
                let ob = SelectObject(mem_dc, pb);
                let op = SelectObject(mem_dc, pp);
                let _ = RoundRect(
                    mem_dc,
                    badge_rc.left,
                    badge_rc.top,
                    badge_rc.right,
                    badge_rc.bottom,
                    scale(6),
                    scale(6),
                );
                SelectObject(mem_dc, ob);
                SelectObject(mem_dc, op);
                let _ = DeleteObject(pb);
                let _ = DeleteObject(pp);

                SelectObject(mem_dc, font_badge);
                SetTextColor(mem_dc, if item.accent { accent } else { txt_sub });
                let mut brc = badge_rc;
                draw_text(mem_dc, &item.badge, &mut brc, DT_CENTER);
            }
        }

        SelectObject(mem_dc, old_font);
        let _ = DeleteObject(font_title);
        let _ = DeleteObject(font_small);
        let _ = DeleteObject(font_badge);

        let _ = BitBlt(hdc, 0, 0, w, h, mem_dc, 0, 0, SRCCOPY);
        SelectObject(mem_dc, old_bmp);
        let _ = DeleteObject(bmp);
        let _ = DeleteDC(mem_dc);
    }

    unsafe {
        let _ = EndPaint(hwnd, &ps);
    }
}

unsafe fn create_ui_font(height_px: i32, weight: i32) -> windows::Win32::Graphics::Gdi::HFONT {
    CreateFontW(
        -height_px,
        0,
        0,
        0,
        weight,
        0,
        0,
        0,
        1,
        0,
        0,
        5,
        0,
        w!("Segoe UI"),
    )
}

unsafe fn draw_text(
    hdc: windows::Win32::Graphics::Gdi::HDC,
    text: &str,
    rc: &mut RECT,
    align: windows::Win32::Graphics::Gdi::DRAW_TEXT_FORMAT,
) {
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    DrawTextW(
        hdc,
        &mut wide,
        rc,
        align | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
    );
}

unsafe fn draw_folder_icon(
    hdc: windows::Win32::Graphics::Gdi::HDC,
    x: i32,
    y: i32,
    size: i32,
) {
    let tab_brush = CreateSolidBrush(rgb(232, 168, 42));
    let tab_pen = CreatePen(PS_SOLID, 1, rgb(214, 150, 30));
    let ob = SelectObject(hdc, tab_brush);
    let op = SelectObject(hdc, tab_pen);
    let _ = RoundRect(hdc, x, y, x + size * 5 / 9, y + size / 2, 3, 3);
    SelectObject(hdc, ob);
    SelectObject(hdc, op);
    let _ = DeleteObject(tab_brush);
    let _ = DeleteObject(tab_pen);

    let body_brush = CreateSolidBrush(rgb(248, 196, 68));
    let body_pen = CreatePen(PS_SOLID, 1, rgb(224, 166, 36));
    let ob = SelectObject(hdc, body_brush);
    let op = SelectObject(hdc, body_pen);
    let _ = RoundRect(
        hdc,
        x,
        y + size / 5,
        x + size,
        y + size,
        (size / 5).max(2),
        (size / 5).max(2),
    );
    SelectObject(hdc, ob);
    SelectObject(hdc, op);
    let _ = DeleteObject(body_brush);
    let _ = DeleteObject(body_pen);
}
