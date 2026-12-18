use std::collections::HashMap;
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;

use windows::core::{w, Interface, VARIANT};
use windows::Win32::Foundation::{BOOL, HWND, LPARAM};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree, IServiceProvider};
use windows::Win32::UI::Shell::{
    IFolderView, IPersistFolder2, IShellBrowser, IShellWindows, IWebBrowserApp,
    SHGetNameFromIDList, SID_STopLevelBrowser, SIGDN_FILESYSPATH, ShellWindows,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowExW, GetClassNameW, IsWindowVisible,
};

#[derive(Debug, Clone)]
pub struct ExplorerTab {
    pub top_hwnd: HWND,
    pub is_active_tab: bool,
    pub z_order: usize,
    pub path: PathBuf,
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

pub fn is_explorer_window(hwnd: HWND) -> bool {
    let class = get_class_name(hwnd);
    class == "CabinetWClass" || class == "ExploreWClass"
}

pub fn get_active_path_for_explorer(target_top_hwnd: HWND) -> Option<PathBuf> {
    let tabs = get_explorer_tabs().ok()?;
    tabs.into_iter()
        .find(|t| t.top_hwnd == target_top_hwnd && t.is_active_tab)
        .map(|t| t.path)
}

pub fn get_explorer_tabs() -> windows::core::Result<Vec<ExplorerTab>> {
    let z_orders = collect_cabinet_z_order();

    let shell_windows: IShellWindows =
        unsafe { CoCreateInstance(&ShellWindows, None, CLSCTX_ALL)? };
    let count = unsafe { shell_windows.Count()? };

    let mut tabs = Vec::new();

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

        if !is_explorer_window(top_hwnd) {
            continue;
        }

        let Ok(sp) = disp.cast::<IServiceProvider>() else {
            continue;
        };
        let Ok(browser) = (unsafe { sp.QueryService::<IShellBrowser>(&SID_STopLevelBrowser) })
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
        });
    }

    tabs.sort_by_key(|t| (t.z_order, !t.is_active_tab));
    Ok(tabs)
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

fn collect_cabinet_z_order() -> HashMap<usize, usize> {
    struct State {
        index: usize,
        map: HashMap<usize, usize>,
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let state = unsafe { &mut *(lparam.0 as *mut State) };
        if is_explorer_window(hwnd) {
            state.map.insert(hwnd.0 as usize, state.index);
            state.index += 1;
        }
        BOOL(1)
    }

    let mut state = State {
        index: 0,
        map: HashMap::new(),
    };
    unsafe {
        let _ = EnumWindows(Some(enum_proc), LPARAM(&mut state as *mut State as isize));
    }
    state.map
}
