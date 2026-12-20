//! File Manager Path Discovery:
//! - Windows Explorer (Win10 + Win11 multi-tab `ShellTabWindowClass` active tab detection + Z-Order)
//! - Total Commander (`TTOTAL_CMD` -> `TPathPanel`)
//! - Directory Opus (`dopus.lister` -> path edit / breadcrumb)

use std::collections::HashMap;
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};

use windows::core::{w, Interface, VARIANT};
use windows::Win32::Foundation::{BOOL, HWND, LPARAM};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree, IServiceProvider};
use windows::Win32::UI::Shell::{
    IFolderView, IPersistFolder2, IShellBrowser, IShellWindows, IWebBrowserApp,
    SHGetNameFromIDList, SID_STopLevelBrowser, SIGDN_FILESYSPATH, ShellWindows,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, EnumWindows, FindWindowExW, GetAncestor, GetClassNameW, GetGUIThreadInfo,
    GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible, GA_PARENT, GUITHREADINFO,
    GUI_INMENUMODE,
};

#[derive(Debug, Clone)]
pub struct ExplorerTab {
    pub top_hwnd: HWND,
    pub is_active_tab: bool,
    pub z_order: usize,
    pub path: PathBuf,
    pub app_label: String,
}

impl ExplorerTab {
    pub fn folder_name(&self) -> String {
        self.path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| self.path.to_string_lossy().into_owned())
    }

    pub fn parent_display(&self) -> String {
        self.path
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default()
    }
}

pub fn get_class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let len = unsafe { GetClassNameW(hwnd, &mut buf) };
    if len <= 0 {
        return String::new();
    }
    OsString::from_wide(&buf[..len as usize])
        .to_string_lossy()
        .into_owned()
}

fn get_window_text(hwnd: HWND) -> String {
    let mut buf = [0u16; 512];
    let len = unsafe { GetWindowTextW(hwnd, &mut buf) };
    if len <= 0 {
        return String::new();
    }
    OsString::from_wide(&buf[..len as usize])
        .to_string_lossy()
        .into_owned()
}

#[inline]
fn class_name_matches(hwnd: HWND, targets: &[&str]) -> bool {
    let mut buf = [0u16; 64];
    let len = unsafe { GetClassNameW(hwnd, &mut buf) };
    if len <= 0 {
        return false;
    }
    let slice = &buf[..len as usize];
    targets.iter().any(|t| {
        t.len() == slice.len() && t.bytes().zip(slice.iter()).all(|(b, &w)| b as u16 == w)
    })
}

pub fn is_explorer_window(hwnd: HWND) -> bool {
    class_name_matches(
        hwnd,
        &["CabinetWClass", "ExploreWClass", "TTOTAL_CMD", "dopus.lister"],
    )
}

pub fn is_native_windows_explorer(hwnd: HWND) -> bool {
    class_name_matches(hwnd, &["CabinetWClass", "ExploreWClass"])
}

/// 无阻塞内核态检查：确认当前资源管理器窗口的输入焦点正位于「文件列表区域」
/// （兼容 Win10/Win11 的 `DUIViewWndClassName -> DirectUIHWND`、`SHELLDLL_DefView -> DirectUIHWND` 与 `SysListView32`），
/// 同时排除右键菜单模式（`GUI_INMENUMODE`）、文本光标激活态（`hwndCaret != 0`）、重命名框（`Edit`）、地址栏、搜索框与左侧导航树。
pub fn is_explorer_file_list_focused(top_hwnd: HWND) -> bool {
    if top_hwnd.0.is_null() {
        return false;
    }
    unsafe {
        // 先用 tid=0 读取实际前台线程（兼容 Win11 多标签跨线程宿主），拿不到再回退 top_hwnd 所属线程
        let mut gui = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        let got = if GetGUIThreadInfo(0, &mut gui).is_ok() && !gui.hwndFocus.0.is_null() {
            true
        } else {
            let tid = GetWindowThreadProcessId(top_hwnd, None);
            tid != 0 && GetGUIThreadInfo(tid, &mut gui).is_ok() && !gui.hwndFocus.0.is_null()
        };
        if !got {
            return false;
        }
        // 正在右键菜单中或存在文本输入光标（重命名/编辑框/地址栏）时绝不拦截
        if (gui.flags.0 & GUI_INMENUMODE.0) != 0 || !gui.hwndCaret.0.is_null() {
            return false;
        }
        let mut focus_buf = [0u16; 64];
        let flen = GetClassNameW(gui.hwndFocus, &mut focus_buf);
        if flen <= 0 {
            return false;
        }
        let fslice = &focus_buf[..flen as usize];
        let eq_ascii = |s: &str| {
            s.len() == fslice.len() && s.bytes().zip(fslice.iter()).all(|(b, &w)| b as u16 == w)
        };
        if !eq_ascii("DirectUIHWND") && !eq_ascii("SysListView32") {
            return false;
        }
        // 反向排除非文件列表区域（如 Ribbon / 地址栏 / 搜索框 / 导航树）
        let mut cur = gui.hwndFocus;
        for _ in 0..5 {
            let parent = GetAncestor(cur, GA_PARENT);
            if parent.0.is_null() || parent == top_hwnd {
                break;
            }
            let pcls = get_class_name(parent);
            if matches!(
                pcls.as_str(),
                "TravelBand"
                    | "Address Band Root"
                    | "Search Box"
                    | "UniversalSearchBand"
                    | "UIRibbonCommandBarDock"
                    | "NetUIHWND"
                    | "NamespaceTreeControl"
            ) {
                return false;
            }
            cur = parent;
        }
        true
    }
}

pub fn get_active_path_for_explorer(target_top_hwnd: HWND) -> Option<PathBuf> {
    let cls = get_class_name(target_top_hwnd);
    if cls == "TTOTAL_CMD" {
        return extract_total_commander_path(target_top_hwnd);
    }
    if cls == "dopus.lister" {
        return extract_dopus_path(target_top_hwnd);
    }
    let tabs = get_explorer_tabs().ok()?;
    tabs.into_iter()
        .find(|t| t.top_hwnd == target_top_hwnd && t.is_active_tab)
        .map(|t| t.path)
}

pub fn get_explorer_tabs() -> windows::core::Result<Vec<ExplorerTab>> {
    let (z_orders, third_party) = collect_file_managers();
    let mut tabs = Vec::new();

    // 1. Windows Explorer (COM IShellWindows + Win11 multi-tab)
    if let Ok(shell_windows) =
        unsafe { CoCreateInstance::<_, IShellWindows>(&ShellWindows, None, CLSCTX_ALL) }
    {
        if let Ok(count) = unsafe { shell_windows.Count() } {
            for i in 0..count {
                let Ok(disp) = (unsafe { shell_windows.Item(&VARIANT::from(i)) }) else {
                    continue;
                };
                let top_hwnd = match disp.cast::<IWebBrowserApp>() {
                    Ok(web) => match unsafe { web.HWND() } {
                        Ok(h) => HWND(h.0 as *mut _),
                        Err(_) => continue,
                    },
                    Err(_) => continue,
                };
                let cls = get_class_name(top_hwnd);
                if cls != "CabinetWClass" && cls != "ExploreWClass" {
                    continue;
                }
                let Ok(sp) = disp.cast::<IServiceProvider>() else {
                    continue;
                };
                let Ok(browser) =
                    (unsafe { sp.QueryService::<IShellBrowser>(&SID_STopLevelBrowser) })
                else {
                    continue;
                };
                let Ok(tab_hwnd) = (unsafe { browser.GetWindow() }) else {
                    continue;
                };
                let Ok(view) = (unsafe { browser.QueryActiveShellView() }) else {
                    continue;
                };
                let Ok(folder_view) = view.cast::<IFolderView>() else {
                    continue;
                };
                let Ok(persist) = (unsafe { folder_view.GetFolder::<IPersistFolder2>() }) else {
                    continue;
                };
                let Ok(pidl) = (unsafe { persist.GetCurFolder() }) else {
                    continue;
                };

                let path = unsafe {
                    let name = SHGetNameFromIDList(pidl, SIGDN_FILESYSPATH);
                    CoTaskMemFree(Some(pidl as *const _));
                    match name {
                        Ok(pwstr) => {
                            let s = pwstr.to_string().ok();
                            CoTaskMemFree(Some(pwstr.0 as *const _));
                            s.map(PathBuf::from)
                        }
                        Err(_) => None,
                    }
                };
                let Some(path) = path else {
                    continue;
                };

                let active_tab_hwnd = find_active_shell_tab(top_hwnd);
                let is_active_tab = match active_tab_hwnd {
                    Some(active) => active == tab_hwnd,
                    None => true,
                };
                let z_order = *z_orders.get(&(top_hwnd.0 as usize)).unwrap_or(&usize::MAX);

                tabs.push(ExplorerTab {
                    top_hwnd,
                    is_active_tab,
                    z_order,
                    path,
                    app_label: "Explorer".into(),
                });
            }
        }
    }

    // 2. 第三方文件管理器（Total Commander / Directory Opus）
    for (hwnd, z_order, cls) in third_party {
        let (path_opt, label) = if cls == "TTOTAL_CMD" {
            (extract_total_commander_path(hwnd), "Total Commander")
        } else {
            (extract_dopus_path(hwnd), "Directory Opus")
        };
        if let Some(path) = path_opt {
            tabs.push(ExplorerTab {
                top_hwnd: hwnd,
                is_active_tab: true,
                z_order,
                path,
                app_label: label.into(),
            });
        }
    }

    tabs.sort_by_key(|t| (t.z_order, !t.is_active_tab));
    Ok(tabs)
}

fn extract_total_commander_path(tc_hwnd: HWND) -> Option<PathBuf> {
    struct State {
        found: Option<PathBuf>,
    }
    unsafe extern "system" fn proc_child(child: HWND, lparam: LPARAM) -> BOOL {
        let st = unsafe { &mut *(lparam.0 as *mut State) };
        if st.found.is_some() {
            return BOOL(0);
        }
        let cls = get_class_name(child);
        if cls == "TPathPanel" || cls == "Window" {
            let txt = get_window_text(child);
            if let Some(p) = parse_existing_dir_from_text(&txt) {
                st.found = Some(p);
                return BOOL(0);
            }
        }
        BOOL(1)
    }
    let mut st = State { found: None };
    unsafe {
        let _ = EnumChildWindows(tc_hwnd, Some(proc_child), LPARAM(&mut st as *mut _ as isize));
    }
    st.found
}

fn extract_dopus_path(dopus_hwnd: HWND) -> Option<PathBuf> {
    // 优先检查子控件中的路径栏文本，回退检查窗口标题
    struct State {
        found: Option<PathBuf>,
    }
    unsafe extern "system" fn proc_child(child: HWND, lparam: LPARAM) -> BOOL {
        let st = unsafe { &mut *(lparam.0 as *mut State) };
        if st.found.is_some() {
            return BOOL(0);
        }
        let cls = get_class_name(child);
        if cls == "dopus.breadcrumb" || cls == "Edit" || cls == "dopus.filedisplay" {
            let txt = get_window_text(child);
            if let Some(p) = parse_existing_dir_from_text(&txt) {
                st.found = Some(p);
                return BOOL(0);
            }
        }
        BOOL(1)
    }
    let mut st = State { found: None };
    unsafe {
        let _ = EnumChildWindows(
            dopus_hwnd,
            Some(proc_child),
            LPARAM(&mut st as *mut _ as isize),
        );
    }
    st.found.or_else(|| {
        let title = get_window_text(dopus_hwnd);
        parse_existing_dir_from_text(&title)
    })
}

fn parse_existing_dir_from_text(raw: &str) -> Option<PathBuf> {
    let trimmed = raw
        .trim()
        .trim_end_matches("*.*")
        .trim_end_matches('>')
        .trim();
    if trimmed.len() >= 3
        && trimmed.as_bytes()[0].is_ascii_alphabetic()
        && trimmed.as_bytes()[1] == b':'
        && trimmed.as_bytes()[2] == b'\\'
    {
        let p = Path::new(trimmed);
        if p.is_dir() {
            return Some(p.to_path_buf());
        }
    }
    None
}

fn find_active_shell_tab(top_hwnd: HWND) -> Option<HWND> {
    let mut first_tab: Option<HWND> = None;
    let mut prev = HWND::default();

    loop {
        let next = unsafe { FindWindowExW(top_hwnd, prev, w!("ShellTabWindowClass"), None) }.ok();
        let Some(child) = next else {
            break;
        };
        if child.0.is_null() {
            break;
        }
        if first_tab.is_none() {
            first_tab = Some(child);
        }
        if unsafe { IsWindowVisible(child).as_bool() } {
            return Some(child);
        }
        prev = child;
    }

    first_tab
}

fn collect_file_managers() -> (HashMap<usize, usize>, Vec<(HWND, usize, String)>) {
    struct State {
        index: usize,
        map: HashMap<usize, usize>,
        third_party: Vec<(HWND, usize, String)>,
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let state = unsafe { &mut *(lparam.0 as *mut State) };
        let cls = get_class_name(hwnd);
        if cls == "CabinetWClass" || cls == "ExploreWClass" {
            state.map.insert(hwnd.0 as usize, state.index);
            state.index += 1;
        } else if (cls == "TTOTAL_CMD" || cls == "dopus.lister")
            && IsWindowVisible(hwnd).as_bool()
        {
            state.third_party.push((hwnd, state.index, cls));
            state.index += 1;
        }
        BOOL(1)
    }

    let mut state = State {
        index: 0,
        map: HashMap::new(),
        third_party: Vec::new(),
    };
    unsafe {
        let _ = EnumWindows(Some(enum_proc), LPARAM(&mut state as *mut State as isize));
    }
    (state.map, state.third_party)
}
