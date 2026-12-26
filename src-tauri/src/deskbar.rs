//! 桌面边上的 Dock 栏（窗口 label: deskbar，画面在 src/deskbar/DeskbarWindow.vue）。
//!
//! 窗口贴着主屏的一边、从头到尾一整条，透明、置顶、不抢焦点，大部分地方是空的，所以平时整块「点得穿」。
//! 一条后台线程每 25 毫秒看一眼鼠标：
//!   - 进了那条栏的范围，就让窗口能接鼠标；离开就重新点得穿
//!   - 该让开的时候（看存在方式）让它缩回去；鼠标顶住屏幕边，再把它叫出来
//!   - 前台是全屏的东西（游戏、视频）时一律不出来
//! 不出来的时候窗口是真的藏掉的，不会有一块透明的置顶窗口压在游戏上面。
//!
//! 底板的磨砂：透明窗口里的 CSS 模糊糊不到窗口后面的东西，系统的亚克力又只能铺满整个窗口。
//! 所以拿壁纸自己糊一张，按屏幕位置对齐贴在底板里 —— 和 Win11 云母是一个办法，也不吃显卡。
//!
//! 只在 Windows 上有：Mac 自带 Dock。

use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

/// 屏幕上的一块，物理像素
#[derive(Clone, Copy, Default, PartialEq, Serialize, Deserialize, Debug)]
pub struct Rect {
    pub l: i32,
    pub t: i32,
    pub r: i32,
    pub b: i32,
}

/// 主屏、去掉任务栏之后的范围、缩放
#[derive(Clone, Copy, Default, PartialEq, Serialize, Debug)]
pub struct Area {
    pub screen: Rect,
    pub work: Rect,
    pub scale: f64,
}

#[derive(Serialize)]
pub struct SiteInfo {
    title: String,
    icon: Option<String>,
}

/// 什么时候该露出来。只管判断，不碰窗口，好单独测
#[derive(Default)]
#[cfg_attr(not(windows), allow(dead_code))]
struct Gate {
    revealed: bool,
    edge: Option<Instant>,
    away: Option<Instant>,
}

#[cfg_attr(not(windows), allow(dead_code))]
impl Gate {
    /// at_edge 鼠标顶着屏幕边；near 鼠标还在栏附近；away 该让开（被挡着，或者设成平时藏起来）；
    /// reveal 顶屏幕边能不能叫出来；full 前台是全屏的东西；peek 正在设置里调样子
    #[allow(clippy::too_many_arguments)]
    fn show(&mut self, at_edge: bool, near: bool, away: bool, reveal: bool, full: bool, peek: bool, now: Instant) -> bool {
        if !away || full || !reveal {
            *self = Gate::default();
        } else if self.revealed {
            if near {
                self.away = None;
            } else if now - *self.away.get_or_insert(now) > Duration::from_millis(350) {
                *self = Gate::default();
            }
        } else if at_edge {
            // 顶住屏幕边停一小会儿才出来，路过不算
            self.revealed = now - *self.edge.get_or_insert(now) > Duration::from_millis(140);
        } else {
            self.edge = None;
        }
        !full && (!away || self.revealed || peek)
    }
}

/// 靠屏幕哪一边
#[derive(Clone, Copy, PartialEq, Serialize, Deserialize, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Bottom,
    Top,
    Left,
    Right,
}

/// 一直显示 / 被窗口挡住就让开 / 平时藏起来
#[derive(Clone, Copy, PartialEq, Serialize, Deserialize, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Always,
    Dodge,
    Hide,
}

/// (鼠标顶着屏幕这一边、鼠标还在栏附近)，都要在栏的那一段范围里才算
#[cfg_attr(not(windows), allow(dead_code))]
fn touch(side: Side, x: i32, y: i32, rest: &Rect, screen: &Rect) -> (bool, bool) {
    let upright = matches!(side, Side::Left | Side::Right);
    let along = if upright { y > rest.t - 40 && y < rest.b + 40 } else { x > rest.l - 40 && x < rest.r + 40 };
    let (edge, near) = match side {
        Side::Bottom => (y >= screen.b - 2, y > rest.t - 30),
        Side::Top => (y <= screen.t + 1, y < rest.b + 30),
        Side::Left => (x <= screen.l + 1, x < rest.r + 30),
        Side::Right => (x >= screen.r - 2, x > rest.l - 30),
    };
    (along && edge, along && near)
}

/// 资源管理器窗口的标题是不是这个文件夹（都已经小写）：「名字」「名字 - 文件资源管理器」「名字 和另外 1 个标签页 - …」
#[cfg_attr(not(windows), allow(dead_code))]
fn folder_title(title: &str, name: &str) -> bool {
    title.strip_prefix(name).is_some_and(|r| r.is_empty() || [" - ", " 和另外 ", " and "].iter().any(|s| r.starts_with(s)))
}

/// desktop.ini 里指的那张 .ico（可能是相对路径）
#[cfg_attr(not(windows), allow(dead_code))]
fn icon_in_ini(text: &str) -> Option<String> {
    let value = |key: &str| {
        text.lines().find_map(|l| {
            let (k, v) = l.split_once('=')?;
            k.trim().eq_ignore_ascii_case(key).then(|| v.trim().to_string())
        })
    };
    let v = value("IconResource").or_else(|| value("IconFile"))?;
    let file = match v.rsplit_once(',') {
        Some((f, n)) if n.trim().parse::<i32>().is_ok() => f.trim(),
        _ => v.as_str(),
    };
    file.to_ascii_lowercase().ends_with(".ico").then(|| file.trim_matches('"').to_string())
}

#[cfg(windows)]
pub use win::*;

#[cfg(windows)]
mod win {
    use super::{touch, Area, Gate, Mode, Rect, Side};
    use std::collections::HashMap;
    use std::path::Path;
    use std::ptr::null_mut;
    use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    use tauri::{AppHandle, Emitter, Manager};
    use winapi::shared::minwindef::{BOOL, DWORD, LPARAM};
    use winapi::shared::windef::{HWND, POINT, RECT};
    use winapi::um::winuser::*;

    const LABEL: &str = "deskbar";

    static RUNNING: AtomicBool = AtomicBool::new(false);
    /// 画面刚（重新）加载：把现在的状态重新报一遍
    static RESEND: AtomicBool = AtomicBool::new(false);
    /// 在设置里调样式时，被挡住也先亮出来看一眼，看到这个时刻为止
    static PEEK: Mutex<Option<Instant>> = Mutex::new(None);
    /// 栏平时占的范围、鼠标在上面时（放大了）占的范围
    static REST: Mutex<Rect> = Mutex::new(Rect { l: 0, t: 0, r: 0, b: 0 });
    static HOT: Mutex<Rect> = Mutex::new(Rect { l: 0, t: 0, r: 0, b: 0 });
    /// 靠哪边、窗口从屏幕边往里要多厚（不含缩放）
    static SPOT: Mutex<(Side, f64)> = Mutex::new((Side::Bottom, 0.0));
    /// 怎么待着、顶屏幕边出不出来
    static STAY: Mutex<(Mode, bool)> = Mutex::new((Mode::Dodge, true));
    /// 要盯着「开没开」的程序路径，小写
    static TARGETS: Mutex<Vec<String>> = Mutex::new(Vec::new());
    /// 要盯着「换没换图标」的文件夹
    static FOLDERS: Mutex<Vec<String>> = Mutex::new(Vec::new());

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    impl Rect {
        fn of(r: RECT) -> Self {
            Rect { l: r.left, t: r.top, r: r.right, b: r.bottom }
        }
        fn has(&self, p: POINT) -> bool {
            p.x >= self.l && p.x < self.r && p.y >= self.t && p.y < self.b
        }
        /// 两块叠在一起的部分有没有超过 n 像素宽、n 像素高
        fn overlaps(&self, o: &Rect, n: i32) -> bool {
            self.r.min(o.r) - self.l.max(o.l) > n && self.b.min(o.b) - self.t.max(o.t) > n
        }
        fn covers(&self, o: &Rect) -> bool {
            self.l <= o.l && self.t <= o.t && self.r >= o.r && self.b >= o.b
        }
    }

    fn cursor() -> POINT {
        let mut p = POINT { x: 0, y: 0 };
        unsafe { GetCursorPos(&mut p) };
        p
    }

    fn area(scale: f64) -> Area {
        unsafe {
            let m = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
            let mut mi: MONITORINFO = std::mem::zeroed();
            mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            GetMonitorInfoW(m, &mut mi);
            Area { screen: Rect::of(mi.rcMonitor), work: Rect::of(mi.rcWork), scale }
        }
    }

    fn cloaked(h: HWND) -> bool {
        use windows::Win32::Foundation::HWND as H;
        use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
        let mut v = 0u32;
        unsafe { DwmGetWindowAttribute(H(h as _), DWMWA_CLOAKED, &mut v as *mut _ as *mut _, 4).is_ok() && v != 0 }
    }

    /// 看得见的外框，不含四周那几像素透明的拖拽边
    fn frame(h: HWND) -> Rect {
        use windows::Win32::Foundation::{HWND as H, RECT as R};
        use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
        let mut r = R::default();
        unsafe {
            if DwmGetWindowAttribute(H(h as _), DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut _ as *mut _, std::mem::size_of::<R>() as u32).is_ok() {
                return Rect { l: r.left, t: r.top, r: r.right, b: r.bottom };
            }
            let mut r: RECT = std::mem::zeroed();
            GetWindowRect(h, &mut r);
            Rect::of(r)
        }
    }

    fn class(h: HWND) -> String {
        let mut b = [0u16; 128];
        let n = unsafe { GetClassNameW(h, b.as_mut_ptr(), 128) };
        String::from_utf16_lossy(&b[..n.max(0) as usize])
    }

    fn pid(h: HWND) -> DWORD {
        let mut p = 0;
        unsafe { GetWindowThreadProcessId(h, &mut p) };
        p
    }

    /// 桌面、任务栏、开始菜单这些系统自己的东西
    fn shell(h: HWND) -> bool {
        matches!(
            class(h).as_str(),
            "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "Windows.UI.Core.CoreWindow"
                | "NotifyIconOverflowWindow" | "TopLevelWindowForOverflowXamlIsland" | "XamlExplorerHostIslandWindow"
        )
    }

    /// 从上到下走一遍所有顶层窗口，f 返回 false 就停
    fn each_window<F: FnMut(HWND) -> bool>(mut f: F) {
        unsafe extern "system" fn cb<F: FnMut(HWND) -> bool>(h: HWND, l: LPARAM) -> BOOL {
            (*(l as *mut F))(h) as BOOL
        }
        unsafe { EnumWindows(Some(cb::<F>), &mut f as *mut F as LPARAM) };
    }

    /// 有没有窗口盖在这条栏上。悬浮球、点得穿的浮层、我们自己的小窗不算
    fn covered(rest: &Rect, main: HWND) -> bool {
        let mut hit = false;
        each_window(|h| {
            hit = covers(h, rest, main);
            !hit
        });
        hit
    }

    fn covers(h: HWND, rest: &Rect, main: HWND) -> bool {
        unsafe {
            if IsWindowVisible(h) == 0 || IsIconic(h) != 0 {
                return false;
            }
            let ex = GetWindowLongW(h, GWL_EXSTYLE) as DWORD;
            if ex & (WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE) != 0 {
                return false;
            }
            if ex & WS_EX_LAYERED != 0 {
                let (mut key, mut alpha, mut flags) = (0, 255u8, 0);
                if GetLayeredWindowAttributes(h, &mut key, &mut alpha, &mut flags) != 0 && flags & LWA_ALPHA != 0 && alpha < 8 {
                    return false;
                }
            }
        }
        (h == main || pid(h) != std::process::id()) && frame(h).overlaps(rest, 3) && !shell(h) && !cloaked(h)
    }

    #[cfg(test)]
    pub fn print_covering(rest: &Rect) {
        each_window(|h| {
            if covers(h, rest, null_mut()) {
                println!("{} {:?} {}", class(h), frame(h), exe_of(pid(h)).unwrap_or_default());
            }
            true
        });
        println!("fullscreen: {}", fullscreen(&area(1.0).screen));
    }

    /// 前台是不是全屏的游戏 / 视频。最大化的普通窗口不算
    fn fullscreen(screen: &Rect) -> bool {
        unsafe {
            let h = GetForegroundWindow();
            if h.is_null() || pid(h) == std::process::id() || shell(h) || !frame(h).covers(screen) {
                return false;
            }
            !(IsZoomed(h) != 0 && GetWindowLongW(h, GWL_STYLE) as DWORD & WS_CAPTION == WS_CAPTION)
        }
    }

    fn exe_of(pid: DWORD) -> Option<String> {
        use winapi::um::handleapi::CloseHandle;
        use winapi::um::processthreadsapi::OpenProcess;
        use winapi::um::winbase::QueryFullProcessImageNameW;
        use winapi::um::winnt::PROCESS_QUERY_LIMITED_INFORMATION;
        unsafe {
            let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if p.is_null() {
                return None;
            }
            let mut b = [0u16; 1024];
            let mut n = 1024;
            let ok = QueryFullProcessImageNameW(p, 0, b.as_mut_ptr(), &mut n);
            CloseHandle(p);
            (ok != 0).then(|| String::from_utf16_lossy(&b[..n as usize]).to_lowercase())
        }
    }

    /// 盯着的那几个程序里，现在开着的
    fn running(targets: &[String]) -> Vec<String> {
        use winapi::um::handleapi::{CloseHandle, INVALID_HANDLE_VALUE};
        use winapi::um::tlhelp32::*;
        let mut by_name: HashMap<String, Vec<&String>> = HashMap::new();
        for t in targets {
            if let Some(n) = Path::new(t).file_name() {
                by_name.entry(n.to_string_lossy().to_string()).or_default().push(t);
            }
        }
        let mut out: Vec<String> = Vec::new();
        if by_name.is_empty() {
            return out;
        }
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap == INVALID_HANDLE_VALUE {
                return out;
            }
            let mut e: PROCESSENTRY32W = std::mem::zeroed();
            e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as DWORD;
            let mut ok = Process32FirstW(snap, &mut e);
            while ok != 0 {
                let n = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
                let name = String::from_utf16_lossy(&e.szExeFile[..n]).to_lowercase();
                // 名字对上了才去问完整路径，几百个进程挨个问太浪费
                if let Some(list) = by_name.get(&name) {
                    if let Some(full) = exe_of(e.th32ProcessID) {
                        if list.iter().any(|t| **t == full) && !out.contains(&full) {
                            out.push(full);
                        }
                    }
                }
                ok = Process32NextW(snap, &mut e);
            }
            CloseHandle(snap);
        }
        out.sort();
        out
    }

    fn wallpaper_path() -> Option<std::path::PathBuf> {
        let mut b = [0u16; 512];
        let ok = unsafe { SystemParametersInfoW(SPI_GETDESKWALLPAPER, 512, b.as_mut_ptr() as *mut _, 0) };
        let n = b.iter().position(|&c| c == 0).unwrap_or(0);
        if ok == 0 || n == 0 {
            return None; // 纯色桌面
        }
        Some(String::from_utf16_lossy(&b[..n]).into())
    }

    /// 壁纸换没换：路径 + 修改时间 + 系统转存的那份的修改时间（幻灯片放映只变后者）
    fn wallpaper_sig() -> String {
        let t = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
        let p = wallpaper_path();
        format!("{p:?} {:?} {:?}", p.as_deref().and_then(t), t(&transcoded()))
    }

    fn transcoded() -> std::path::PathBuf {
        dirs::config_dir().unwrap_or_default().join("Microsoft/Windows/Themes/TranscodedWallpaper")
    }

    /// 贴着工作区（去掉任务栏）的一边，从头到尾一整条
    fn place(h: HWND, a: &Area) {
        let (side, thick) = *SPOT.lock().unwrap();
        let t = (thick * a.scale).round() as i32;
        if t <= 0 {
            return;
        }
        let w = a.work;
        let (x, y, cx, cy) = match side {
            Side::Bottom => (w.l, w.b - t, w.r - w.l, t),
            Side::Top => (w.l, w.t, w.r - w.l, t),
            Side::Left => (w.l, w.t, t, w.b - w.t),
            Side::Right => (w.r - t, w.t, t, w.b - w.t),
        };
        unsafe { SetWindowPos(h, HWND_TOPMOST, x, y, cx, cy, SWP_NOACTIVATE) };
    }

    /// 点得穿 / 接鼠标。不能用 Tauri 的 set_ignore_cursor_events：它会按自己记的那份把扩展样式整个重写，
    /// 「点了不抢焦点」（NOACTIVATE）就被冲掉了
    fn through(h: HWND, on: bool) {
        unsafe {
            let keep = GetWindowLongPtrW(h, GWL_EXSTYLE) as DWORD | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
            let pass = WS_EX_TRANSPARENT | WS_EX_LAYERED;
            SetWindowLongPtrW(h, GWL_EXSTYLE, (if on { keep | pass } else { keep & !pass }) as isize);
        }
    }

    fn watch(app: AppHandle) {
        let Some(win) = app.get_webview_window(LABEL) else { return };
        let Ok(raw) = win.hwnd() else { return };
        let hwnd = raw.0 as HWND;
        let main = app.get_webview_window("main").and_then(|w| w.hwnd().ok()).map(|h| h.0 as HWND).unwrap_or(null_mut());

        let mut a = area(win.scale_factor().unwrap_or(1.0));
        let mut gate = Gate::default();
        let (mut inside, mut shown, mut cover, mut full) = (false, None::<bool>, false, false);
        let mut hide_at = None::<Instant>;
        let (mut open, mut paper) = (None::<Vec<String>>, wallpaper_sig());
        let mut folders = None;
        let mut n = 0u32;

        while unsafe { IsWindow(hwnd) } != 0 {
            std::thread::sleep(Duration::from_millis(25));
            n = n.wrapping_add(1);
            if RESEND.swap(false, SeqCst) {
                (shown, open, folders, n) = (None, None, None, 0);
            }

            // 慢的一轮：开着哪些程序、壁纸、屏幕和任务栏变没变
            if n % 60 == 0 {
                let now = running(&TARGETS.lock().unwrap().clone());
                if open.as_ref() != Some(&now) {
                    let _ = app.emit_to(LABEL, "deskbar-open", &now);
                    open = Some(now);
                }
                let now = Some(folder_sig(&FOLDERS.lock().unwrap().clone()));
                if folders != now {
                    folders = now;
                    let _ = app.emit_to(LABEL, "deskbar-folders", ());
                }
                let s = wallpaper_sig();
                if s != paper {
                    paper = s;
                    let _ = app.emit("deskbar-paper", ());
                }
                let b = area(win.scale_factor().unwrap_or(a.scale));
                if b != a {
                    a = b;
                    place(hwnd, &a);
                    let _ = app.emit_to(LABEL, "deskbar-area", a);
                }
            }

            let rest = *REST.lock().unwrap();
            if rest.r <= rest.l {
                continue; // 画面还没量好
            }
            let p = cursor();
            if n % 6 == 0 {
                cover = STAY.lock().unwrap().0 == Mode::Dodge && covered(&rest, main);
                full = fullscreen(&a.screen);
            }

            let peek = PEEK.lock().unwrap().is_some_and(|t| t > Instant::now());
            let (mode, reveal) = *STAY.lock().unwrap();
            let (at_edge, near) = touch(SPOT.lock().unwrap().0, p.x, p.y, &rest, &a.screen);
            let away = mode == Mode::Hide || (mode == Mode::Dodge && cover);
            // 平时藏起来的，不让顶屏幕边就再也叫不出来了
            let show = gate.show(at_edge, near, away, reveal || mode == Mode::Hide, full, peek, Instant::now());

            if shown != Some(show) {
                if show {
                    hide_at = None;
                    unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
                } else {
                    hide_at = Some(Instant::now() + Duration::from_millis(320)); // 等下滑动画放完
                }
                let _ = app.emit_to(LABEL, "deskbar-shown", show);
                shown = Some(show);
            }
            if hide_at.is_some_and(|t| t < Instant::now()) {
                hide_at = None;
                unsafe { ShowWindow(hwnd, SW_HIDE) };
            }

            let zone = if inside { *HOT.lock().unwrap() } else { rest };
            let now = show && zone.has(p);
            if now != inside {
                inside = now;
                through(hwnd, !inside);
                let _ = app.emit_to(LABEL, "deskbar-hover", inside);
            }
        }
        RUNNING.store(false, SeqCst);
    }

    /// 画面加载好了、或者换了位置和存在方式：摆好窗口，拿回屏幕信息，开始盯
    #[tauri::command]
    pub fn deskbar_start(app: AppHandle, side: Side, thick: f64, mode: Mode, reveal: bool) -> Result<Area, String> {
        let win = app.get_webview_window(LABEL).ok_or("没有 Dock 栏窗口")?;
        let hwnd = win.hwnd().map_err(|e| e.to_string())?.0 as HWND;
        *SPOT.lock().unwrap() = (side, thick);
        *STAY.lock().unwrap() = (mode, reveal);
        let a = area(win.scale_factor().unwrap_or(1.0));
        place(hwnd, &a);
        RESEND.store(true, SeqCst);
        if !RUNNING.swap(true, SeqCst) {
            through(hwnd, true);
            std::thread::spawn(move || watch(app));
        }
        Ok(a)
    }

    /// 栏平时和放大时各占屏幕哪一块（物理像素）
    #[tauri::command]
    pub fn deskbar_zone(rest: Rect, hot: Rect) {
        *REST.lock().unwrap() = rest;
        *HOT.lock().unwrap() = hot;
    }

    /// 每个文件夹里那份 desktop.ini 的修改时间：换图标就是改它
    fn folder_sig(folders: &[String]) -> Vec<Option<std::time::SystemTime>> {
        folders.iter().map(|f| std::fs::metadata(Path::new(f).join("desktop.ini")).and_then(|m| m.modified()).ok()).collect()
    }

    /// 文件夹自己换过的图标。直接读那张 ico，不问系统要：系统有缓存，刚换完常常还给旧的。
    /// 没换过、或者图标藏在 exe / dll 里的返回空，由系统来画；不是文件夹就报错
    #[tauri::command]
    pub async fn deskbar_folder(path: String) -> Result<Option<String>, String> {
        use base64::Engine;
        let dir = Path::new(&path);
        if !dir.is_dir() {
            return Err("不是文件夹".into());
        }
        let ini = crate::folder_icon_commands::read_ini(&dir.join("desktop.ini"));
        let Some(ico) = super::icon_in_ini(&ini) else { return Ok(None) };
        let Ok(img) = image::open(dir.join(ico)) else { return Ok(None) };
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).map_err(|e| e.to_string())?;
        Ok(Some(format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(out.into_inner()))))
    }

    #[tauri::command]
    pub fn deskbar_targets(paths: Vec<String>, folders: Vec<String>) {
        *FOLDERS.lock().unwrap() = folders;
        *TARGETS.lock().unwrap() = paths.into_iter().map(|p| p.replace('/', "\\").to_lowercase()).collect();
        RESEND.store(true, SeqCst);
    }

    #[tauri::command]
    pub fn deskbar_peek(ms: u64) {
        *PEEK.lock().unwrap() = Some(Instant::now() + Duration::from_millis(ms));
    }

    /// 糊好的壁纸，整个主屏那么大，缩成六分之一。只有换壁纸才要重新拿：解一张 4K 图不便宜
    #[tauri::command]
    pub async fn deskbar_backdrop() -> Result<Option<String>, String> {
        use base64::Engine;
        use image::imageops::{blur, FilterType};
        const K: u32 = 6;
        let Some(path) = wallpaper_path() else { return Ok(None) };
        let read = |p: &Path| std::fs::read(p).ok().and_then(|b| image::load_from_memory(&b).ok());
        let Some(img) = read(&path).or_else(|| read(&transcoded())) else { return Ok(None) };
        let a = area(1.0);
        let (w, h) = (((a.screen.r - a.screen.l) as u32 / K).max(1), ((a.screen.b - a.screen.t) as u32 / K).max(1));
        // 壁纸默认是「填充」：等比放大铺满再居中裁
        let mut small = blur(&img.thumbnail(w * 3, h * 3).resize_to_fill(w, h, FilterType::Triangle).to_rgb8(), 4.5);
        for p in small.pixels_mut() {
            let y = 0.3 * p[0] as f32 + 0.59 * p[1] as f32 + 0.11 * p[2] as f32;
            for c in p.0.iter_mut() {
                *c = (y + (*c as f32 - y) * 1.45).clamp(0.0, 255.0) as u8;
            }
        }
        let mut out = std::io::Cursor::new(Vec::new());
        small.write_to(&mut out, image::ImageFormat::Png).map_err(|e| e.to_string())?;
        Ok(Some(format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(out.into_inner()))))
    }

    /// 上次点一下收起来的那几个窗口：再点就一起回来，不会只回来一个
    static STOWED: Mutex<Vec<(String, Vec<isize>)>> = Mutex::new(Vec::new());

    /// 跟任务栏一样：在最前面就收起来，不在就叫到最前面。返回有没有找到它的窗口
    fn toggle(key: &str, mut mine: impl FnMut(HWND) -> bool) -> bool {
        // 从最上面往下排
        let mut all: Vec<HWND> = Vec::new();
        each_window(|h| {
            unsafe {
                if IsWindowVisible(h) == 0 || !GetWindow(h, GW_OWNER).is_null() || GetWindowTextLengthW(h) == 0 {
                    return true;
                }
                if GetWindowLongW(h, GWL_EXSTYLE) as DWORD & WS_EX_TOOLWINDOW != 0 {
                    return true;
                }
            }
            if !shell(h) && !cloaked(h) && mine(h) {
                all.push(h);
            }
            true
        });
        let Some(&top) = all.first() else { return false };
        let mut stowed = STOWED.lock().unwrap();
        let back = stowed.iter().position(|(k, _)| k == key).map(|i| stowed.remove(i).1).unwrap_or_default();
        unsafe {
            // 前台是它自己，或者它弹出来的对话框
            let front = GetForegroundWindow();
            // 收起来的窗口有时还挂着「前台」的名，得同时没收着才算
            if all.iter().any(|&h| IsIconic(h) == 0 && (h == front || h == GetAncestor(front, GA_ROOTOWNER))) {
                let up: Vec<HWND> = all.into_iter().filter(|&h| IsIconic(h) == 0).collect();
                for &h in &up {
                    ShowWindowAsync(h, SW_MINIMIZE);
                }
                stowed.push((key.into(), up.into_iter().map(|h| h as isize).collect()));
                return true;
            }
            // 原来在最上面的最后放回来，它还在最上面
            for &h in back.iter().rev() {
                let h = h as HWND;
                if all.contains(&h) && IsIconic(h) != 0 {
                    ShowWindowAsync(h, SW_RESTORE);
                }
            }
            let found = back.iter().map(|&h| h as HWND).find(|h| all.contains(h)).unwrap_or(top);
            if IsIconic(found) != 0 {
                ShowWindowAsync(found, SW_RESTORE);
            }
            // 我们自己不在前台，系统不让直接把别人叫到前面；先发一个什么都不做的鼠标事件就行（PowerToys 也这么做）
            let mut nothing: INPUT = std::mem::zeroed();
            nothing.type_ = INPUT_MOUSE;
            SendInput(1, &mut nothing, std::mem::size_of::<INPUT>() as i32);
            SetForegroundWindow(found);
        }
        true
    }

    fn toggle_app(exe: &str) -> bool {
        let exe = exe.replace('/', "\\").to_lowercase();
        let me = std::process::id();
        let mut seen: HashMap<DWORD, bool> = HashMap::new();
        toggle(&exe, |h| {
            let id = pid(h);
            id != me && *seen.entry(id).or_insert_with(|| exe_of(id).as_deref() == Some(&exe))
        })
    }

    /// 文件夹窗口只能从标题认：正开着的那个标签页叫这个名字，后面可能还跟着「 - 文件资源管理器」
    fn toggle_folder(path: &str) -> bool {
        let Some(name) = Path::new(path).file_name().map(|n| n.to_string_lossy().to_lowercase()) else { return false };
        toggle(&path.to_lowercase(), |h| {
            let (mut c, mut t) = ([0u16; 64], [0u16; 300]);
            let (c, t) = unsafe {
                let (n, l) = (GetClassNameW(h, c.as_mut_ptr(), 64), GetWindowTextW(h, t.as_mut_ptr(), 300));
                (String::from_utf16_lossy(&c[..n as usize]), String::from_utf16_lossy(&t[..l as usize]).to_lowercase())
            };
            c == "CabinetWClass" && super::folder_title(&t, &name)
        })
    }

    fn shell_open(target: &str) -> Result<(), String> {
        let dir = Path::new(target).parent().map(|d| d.to_string_lossy().to_string()).unwrap_or_default();
        let (op, t, d) = (wide("open"), wide(target), wide(&dir));
        let dir = if Path::new(&dir).is_dir() { d.as_ptr() } else { null_mut() };
        let r = unsafe { winapi::um::shellapi::ShellExecuteW(null_mut(), op.as_ptr(), t.as_ptr(), null_mut(), dir, SW_SHOWNORMAL) };
        if r as usize > 32 { Ok(()) } else { Err(format!("打不开（{}）", r as usize)) }
    }

    /// 点了一个图标：开着就叫到前面，没开就打开。返回 true = 是新打开的
    #[tauri::command]
    pub async fn deskbar_open(app: AppHandle, target: String) -> Result<bool, String> {
        let is_exe = target.to_lowercase().ends_with(".exe");
        if is_exe {
            // 就是 XGTools 自己：把主窗口叫出来
            let me = std::env::current_exe().map(|p| p.to_string_lossy().to_lowercase()).unwrap_or_default();
            if target.replace('/', "\\").to_lowercase() == me {
                if let Some(w) = app.get_webview_window("main") {
                    if w.is_focused().unwrap_or(false) {
                        let _ = w.minimize();
                        return Ok(false);
                    }
                    let _ = w.show();
                    let _ = w.unminimize();
                    let _ = w.set_focus();
                }
                return Ok(false);
            }
            if toggle_app(&target) {
                return Ok(false);
            }
            let dir = Path::new(&target).parent().unwrap_or(Path::new("."));
            // 开发版自己带着调试用的 WebView2 变量，不能传给别人，不然别的软件会用错数据目录
            let r = std::process::Command::new(&target)
                .current_dir(dir)
                .env_remove("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS")
                .env_remove("WEBVIEW2_USER_DATA_FOLDER")
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn();
            if r.is_ok() {
                return Ok(true);
            }
        }
        if Path::new(&target).is_dir() && toggle_folder(&target) {
            return Ok(false);
        }
        // 网址、文件夹、快捷方式，还有要管理员权限的程序
        shell_open(&target).map(|_| true)
    }
}

/// 网页的名字和图标，加网址时用
#[tauri::command]
pub async fn deskbar_site(url: String) -> Result<SiteInfo, String> {
    use base64::Engine;
    let c = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(8))
        .user_agent("Mozilla/5.0")
        .build()
        .map_err(|e| e.to_string())?;
    let res = c.get(&url).send().await.map_err(|e| e.to_string())?;
    let base = res.url().clone();
    let html = res.text().await.map_err(|e| e.to_string())?;
    let head: String = html.chars().take(200_000).collect();
    let (title, links) = parse_head(&head);

    let mut tries: Vec<String> = links;
    tries.push("/favicon.svg".into());
    tries.push("/favicon.ico".into());
    let mut icon = None;
    for t in tries {
        if t.starts_with("data:image/") {
            icon = Some(t);
            break;
        }
        let Ok(u) = base.join(&t) else { continue };
        let Ok(r) = c.get(u).send().await else { continue };
        if !r.status().is_success() {
            continue;
        }
        let mime = r.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").split(';').next().unwrap_or("").trim().to_string();
        if !mime.starts_with("image/") {
            continue;
        }
        let Ok(b) = r.bytes().await else { continue };
        if b.is_empty() || b.len() > 2_000_000 {
            continue;
        }
        icon = Some(format!("data:{mime};base64,{}", base64::engine::general_purpose::STANDARD.encode(b)));
        break;
    }
    Ok(SiteInfo { title, icon })
}

/// 从网页源码里挑出标题和图标地址，图标按「清楚的在前」排：svg、苹果桌面图标、尺寸大的
fn parse_head(html: &str) -> (String, Vec<String>) {
    let low = html.to_ascii_lowercase();
    let title = low
        .find("<title")
        .and_then(|i| low[i..].find('>').map(|j| i + j + 1))
        .and_then(|s| low[s..].find("</title").map(|e| html[s..s + e].trim().to_string()))
        .unwrap_or_default();
    let mut found: Vec<(i32, String)> = Vec::new();
    let mut at = 0;
    while let Some(i) = low[at..].find("<link") {
        let s = at + i;
        let e = low[s..].find('>').map(|e| s + e).unwrap_or(low.len());
        let rel = attr(html, &low, s, e, "rel").to_ascii_lowercase();
        let href = attr(html, &low, s, e, "href");
        if rel.contains("icon") && !rel.contains("mask") && !href.is_empty() {
            let size: i32 = attr(html, &low, s, e, "sizes").split('x').next().and_then(|n| n.parse().ok()).unwrap_or(0);
            let score = if href.contains(".svg") || href.starts_with("data:image/svg") { 1000 } else if rel.contains("apple") { 180.max(size) } else { size };
            found.push((-score, href));
        }
        at = e;
    }
    found.sort();
    (title, found.into_iter().map(|f| f.1).collect())
}

/// 标签 [s, e) 里某个属性的值
fn attr(html: &str, low: &str, s: usize, e: usize, name: &str) -> String {
    let tag = &low[s..e];
    let mut at = 0;
    while let Some(i) = tag[at..].find(name) {
        let k = at + i;
        at = k + name.len();
        if !tag[..k].ends_with(|c: char| c.is_ascii_whitespace() || c == '"' || c == '\'') {
            continue;
        }
        let rest = tag[at..].trim_start();
        let Some(v) = rest.strip_prefix('=') else { continue };
        let v = v.trim_start();
        let off = s + tag.len() - v.len();
        let quote = v.chars().next().unwrap_or(' ');
        return if quote == '"' || quote == '\'' {
            html[off + 1..e].split(quote).next().unwrap_or("").to_string()
        } else {
            html[off..e].split(|c: char| c.is_ascii_whitespace() || c == '/').next().unwrap_or("").to_string()
        };
    }
    String::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn head() {
        let (t, l) = parse_head(r#"<HTML><head><title>说说 本</title><link rel="stylesheet" href="a.css"><link href='/i/32.png' rel='icon' sizes=32x32><link rel="apple-touch-icon" href="/apple.png"><link rel="icon" type="image/svg+xml" href="/icon.svg?v=2"/></head>"#);
        assert_eq!(t, "说说 本");
        assert_eq!(l, ["/icon.svg?v=2", "/apple.png", "/i/32.png"]);
    }

    #[test]
    fn gate() {
        let t0 = Instant::now();
        let at = |ms| t0 + Duration::from_millis(ms);
        let mut g = Gate::default();
        // 不用让：一直在；全屏：一直不在，顶到边也不出来
        assert!(g.show(false, false, false, true, false, false, at(0)));
        assert!(!g.show(true, true, false, true, true, false, at(10)));
        assert!(!g.show(true, true, true, true, true, true, at(500)));
        // 该让开：路过屏幕边不算，停住才出来
        assert!(!g.show(false, false, true, true, false, false, at(1000)));
        assert!(!g.show(true, true, true, true, false, false, at(1010)));
        assert!(!g.show(false, true, true, true, false, false, at(1100)));
        assert!(!g.show(true, true, true, true, false, false, at(1400)));
        assert!(g.show(true, true, true, true, false, false, at(1560)));
        // 出来以后：鼠标在上面就留着，挪开一会儿才走，中途回来不走
        assert!(g.show(false, true, true, true, false, false, at(3000)));
        assert!(g.show(false, false, true, true, false, false, at(3100)));
        assert!(g.show(false, true, true, true, false, false, at(3300)));
        assert!(g.show(false, false, true, true, false, false, at(3600)));
        assert!(!g.show(false, false, true, true, false, false, at(4000)));
        // 关了「碰到屏幕边就出来」：怎么顶都不出来；在设置里调样子时照样亮出来
        assert!(!g.show(true, true, true, false, false, false, at(5000)));
        assert!(!g.show(true, true, true, false, false, false, at(5900)));
        assert!(g.show(false, false, true, false, false, true, at(6000)));
    }

    #[test]
    fn explorer_title() {
        assert!(folder_title("xgcode", "xgcode"));
        assert!(folder_title("xgcode - file explorer", "xgcode"));
        assert!(folder_title("xgcode and 2 more tabs - file explorer", "xgcode"));
        assert!(folder_title("xgcode 和另外 1 个标签页 - 文件资源管理器", "xgcode"));
        assert!(!folder_title("xgcode2 - 文件资源管理器", "xgcode"));
        assert!(!folder_title("我的 xgcode", "xgcode"));
    }

    #[test]
    fn folder_ini() {
        assert_eq!(icon_in_ini("[.ShellClassInfo]\r\nIconResource=folder_icon_179.ico,0\r\n").as_deref(), Some("folder_icon_179.ico"));
        assert_eq!(icon_in_ini("iconfile = C:\\图标\\a,b.ico").as_deref(), Some("C:\\图标\\a,b.ico"));
        assert_eq!(icon_in_ini("IconResource=%SystemRoot%\\system32\\imageres.dll,-184"), None);
        assert_eq!(icon_in_ini("[ViewState]\r\nMode="), None);
    }

    #[test]
    fn four_sides() {
        let screen = Rect { l: 0, t: 0, r: 1920, b: 1080 };
        let flat = |t, b| Rect { l: 600, t, r: 1320, b };
        let tall = |l, r| Rect { l, t: 200, r, b: 800 };
        assert_eq!(touch(Side::Bottom, 900, 1079, &flat(948, 1020), &screen), (true, true));
        assert_eq!(touch(Side::Bottom, 100, 1079, &flat(948, 1020), &screen), (false, false));
        assert_eq!(touch(Side::Bottom, 900, 500, &flat(948, 1020), &screen), (false, false));
        assert_eq!(touch(Side::Top, 900, 0, &flat(12, 84), &screen), (true, true));
        assert_eq!(touch(Side::Top, 900, 60, &flat(12, 84), &screen), (false, true));
        assert_eq!(touch(Side::Left, 0, 500, &tall(12, 84), &screen), (true, true));
        assert_eq!(touch(Side::Left, 0, 1000, &tall(12, 84), &screen), (false, false));
        assert_eq!(touch(Side::Right, 1919, 500, &tall(1836, 1908), &screen), (true, true));
        assert_eq!(touch(Side::Right, 1700, 500, &tall(1836, 1908), &screen), (false, false));
    }

    /// 看一眼真实桌面：谁挡着这条栏。只读，手动跑：cargo test --lib who_covers -- --ignored --nocapture
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn who_covers() {
        win::print_covering(&Rect { l: 600, t: 948, r: 1320, b: 1020 });
    }
}

#[cfg(not(windows))]
mod other {
    use super::{Area, Mode, Rect, Side};
    const NO: &str = "只有 Windows 有这条栏";
    #[tauri::command]
    pub fn deskbar_start(side: Side, thick: f64, mode: Mode, reveal: bool) -> Result<Area, String> {
        let _ = (side, thick, mode, reveal);
        Err(NO.into())
    }
    #[tauri::command]
    pub fn deskbar_zone(rest: Rect, hot: Rect) {
        let _ = (rest, hot);
    }
    #[tauri::command]
    pub fn deskbar_targets(paths: Vec<String>, folders: Vec<String>) {
        let _ = (paths, folders);
    }
    #[tauri::command]
    pub async fn deskbar_folder(path: String) -> Result<Option<String>, String> {
        let _ = path;
        Err(NO.into())
    }
    #[tauri::command]
    pub fn deskbar_peek(ms: u64) {
        let _ = ms;
    }
    #[tauri::command]
    pub async fn deskbar_backdrop() -> Result<Option<String>, String> {
        Ok(None)
    }
    #[tauri::command]
    pub async fn deskbar_open(target: String) -> Result<bool, String> {
        let _ = target;
        Err(NO.into())
    }
}
#[cfg(not(windows))]
pub use other::*;
