//! 截图时的「窗口吸附」—— 非 Windows 版。
//!
//! Windows 那份（window_detect.rs）走 UIAutomation 能吸到窗口里的按钮、输入框这一级；
//! macOS 对应的是辅助功能（AX）接口，要用户去「隐私与安全性 → 辅助功能」里授权，
//! 这里先只做**窗口这一级**：用 xcap 列出屏幕上的窗口（它在 macOS 上走
//! CGWindowListCopyWindowInfo，本来就是按 z 序从顶到底给的）。
//!
//! 对外的命令名、参数、返回结构和 Windows 版一模一样，前端不用分平台。

use serde::Serialize;

#[derive(Debug, Serialize, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ElementRect {
    pub min_x: i32,
    pub min_y: i32,
    pub max_x: i32,
    pub max_y: i32,
}

#[derive(Debug, Serialize, Clone)]
pub struct WindowElement {
    pub element_rect: ElementRect,
    pub window_id: u32,
    pub corner_radius: f64,
    /// z 序,0 = 最顶层
    pub z_order: u32,
}

/// macOS 窗口的系统圆角(CSS 像素)
const WINDOW_RADIUS: f64 = 12.0;
/// MacBook 内建屏四角的圆角(CSS 像素,即逻辑点)。实测对着屏幕边缘调出来的值
pub const SCREEN_RADIUS: f64 = 10.0;

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGDisplayIsBuiltin(display: u32) -> u32;
}

/// 这块屏是不是笔记本自带的那块(圆角屏)
pub fn is_builtin(display_id: u32) -> bool {
    unsafe { CGDisplayIsBuiltin(display_id) != 0 }
}

/// Windows 版要一条专门的 COM 线程；这里没有，留个空壳让 lib.rs 的 `.manage()` 不用分平台
pub struct ComThread;

impl ComThread {
    pub fn spawn() -> Self {
        ComThread
    }
}

#[tauri::command]
pub async fn init_ui_elements(_com: tauri::State<'_, ComThread>) -> Result<(), String> {
    Ok(())
}

#[tauri::command]
pub async fn init_ui_elements_cache(_com: tauri::State<'_, ComThread>) -> Result<(), String> {
    Ok(())
}

/// 控件级吸附在 macOS 上还没做：返回空，前端就只按窗口吸附
#[tauri::command]
pub async fn get_element_from_position(
    _com: tauri::State<'_, ComThread>,
    _mouse_x: i32,
    _mouse_y: i32,
) -> Result<Vec<ElementRect>, String> {
    Ok(vec![])
}

#[tauri::command]
pub async fn get_visible_windows() -> Result<Vec<WindowElement>, String> {
    tokio::task::spawn_blocking(|| {
        let windows = xcap::Window::all().map_err(|e| format!("enum windows: {}", e))?;
        // xcap 给的坐标是逻辑点（points）；前端拿去和物理像素的截图比，要乘主屏缩放
        let scale = xcap::Monitor::all()
            .ok()
            .and_then(|ms| ms.into_iter().find(|m| m.is_primary()).map(|m| m.scale_factor()))
            .unwrap_or(1.0) as f64;
        let mut out: Vec<WindowElement> = windows
            .iter()
            .filter(|w| !w.is_minimized() && w.width() > 0 && w.height() > 0)
            .filter(|w| {
                let t = w.title();
                let app = w.app_name();
                // 菜单栏、Dock、壁纸这些系统层的「窗口」不要
                t != "XGTools Screenshot Overlay"
                    && !matches!(app, "Window Server" | "Dock" | "控制中心" | "Control Center")
                    && !(t.is_empty() && app.is_empty())
            })
            .map(|w| {
                let s = |v: f64| (v * scale).round() as i32;
                WindowElement {
                    element_rect: ElementRect {
                        min_x: s(w.x() as f64),
                        min_y: s(w.y() as f64),
                        max_x: s(w.x() as f64 + w.width() as f64),
                        max_y: s(w.y() as f64 + w.height() as f64),
                    },
                    window_id: w.id(),
                    // CSS 像素(前端画框时自己乘缩放)。macOS 窗口的系统圆角大约这么大
                    corner_radius: WINDOW_RADIUS,
                    z_order: 0,
                }
            })
            .collect();
        /*
            整块屏也当一个「窗口」放在最底层:鼠标落在桌面上(没有窗口)时吸附到整屏。
            MacBook 自带屏的四个角是圆的,整屏截图要是按直角裁,四个角上会多出屏幕上
            根本看不见的那几个像素、选框也和屏幕边缘对不上 —— 所以内建屏给它屏幕的圆角,
            外接显示器是直角就给 0。
        */
        if let Ok(ms) = xcap::Monitor::all() {
            if let Some(m) = ms.into_iter().find(|m| m.is_primary()) {
                let sf = m.scale_factor() as f64;
                let p = |v: f64| (v * sf).round() as i32;
                out.push(WindowElement {
                    element_rect: ElementRect {
                        min_x: p(m.x() as f64),
                        min_y: p(m.y() as f64),
                        max_x: p(m.x() as f64 + m.width() as f64),
                        max_y: p(m.y() as f64 + m.height() as f64),
                    },
                    window_id: 0,
                    corner_radius: if is_builtin(m.id()) { SCREEN_RADIUS } else { 0.0 },
                    z_order: 0,
                });
            }
        }
        for (i, r) in out.iter_mut().enumerate() {
            r.z_order = i as u32;
        }
        Ok(out)
    })
    .await
    .map_err(|e| format!("join: {}", e))?
}
