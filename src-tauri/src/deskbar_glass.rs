//! Dock 栏底板的亚克力：实时透出后面的窗口和桌面，糊掉。
//!
//! 系统现成的亚克力只能铺满整个窗口，而栏的窗口是一整条、底板只占中间一段，
//! 所以自己往窗口里挂一层「合成视觉」：每块底板一个，圆角裁好，垫在网页下面。
//! 网页那边只画一层淡淡的颜色和亮边。
//!
//! 全在主线程上跑：合成器要有消息循环的线程，窗口也是主线程的。

use std::cell::RefCell;
use tauri::{Manager, WebviewWindow};
use windows::core::Interface;
use windows::System::DispatcherQueueController;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_HOSTBACKDROPBRUSH};
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::Win32::System::WinRT::{CreateDispatcherQueueController, DispatcherQueueOptions, DQTAT_COM_NONE, DQTYPE_THREAD_CURRENT};
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{CompositionBrush, CompositionRoundedRectangleGeometry, Compositor, ContainerVisual, SpriteVisual};
use windows_numerics::{Vector2, Vector3};

struct Glass {
    hwnd: isize,
    compositor: Compositor,
    brush: CompositionBrush,
    root: ContainerVisual,
    panes: Vec<(SpriteVisual, CompositionRoundedRectangleGeometry)>,
    _target: DesktopWindowTarget,
}

thread_local! {
    static QUEUE: RefCell<Option<DispatcherQueueController>> = const { RefCell::new(None) };
    static GLASS: RefCell<Option<Glass>> = const { RefCell::new(None) };
}

/// 系统设置里的「透明效果」开着没有。关了的话系统只给一块纯色，不如不用
fn allowed() -> bool {
    winreg_dword(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize", "EnableTransparency") != Some(0)
}

fn winreg_dword(key: &str, name: &str) -> Option<u32> {
    use winapi::um::winreg::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    let w = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let (mut v, mut n) = (0u32, 4u32);
    let r = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, w(key).as_ptr(), w(name).as_ptr(), RRF_RT_REG_DWORD, std::ptr::null_mut(), &mut v as *mut u32 as *mut _, &mut n)
    };
    (r == 0).then_some(v)
}

fn build(hwnd: HWND) -> windows::core::Result<Glass> {
    QUEUE.with_borrow_mut(|q| {
        if q.is_none() {
            let o = DispatcherQueueOptions {
                dwSize: std::mem::size_of::<DispatcherQueueOptions>() as u32,
                threadType: DQTYPE_THREAD_CURRENT,
                apartmentType: DQTAT_COM_NONE,
            };
            // 这个线程已经有队列了就会报错，那正好直接用
            *q = unsafe { CreateDispatcherQueueController(o) }.ok();
        }
    });
    let compositor = Compositor::new()?;
    let on = 1i32;
    unsafe { DwmSetWindowAttribute(hwnd, DWMWA_USE_HOSTBACKDROPBRUSH, &on as *const i32 as *const _, 4)? };
    let target = unsafe { compositor.cast::<ICompositorDesktopInterop>()?.CreateDesktopWindowTarget(hwnd, false)? };
    let root = compositor.CreateContainerVisual()?;
    target.SetRoot(&root)?;
    let brush = compositor.CreateHostBackdropBrush()?.cast()?;
    Ok(Glass { hwnd: hwnd.0 as isize, compositor, brush, root, panes: Vec::new(), _target: target })
}

impl Glass {
    fn set(&mut self, rects: &[[f32; 4]], radius: f32, opacity: f32) -> windows::core::Result<()> {
        while self.panes.len() < rects.len() {
            let v = self.compositor.CreateSpriteVisual()?;
            let g = self.compositor.CreateRoundedRectangleGeometry()?;
            v.SetBrush(&self.brush)?;
            v.SetClip(&self.compositor.CreateGeometricClipWithGeometry(&g)?)?;
            self.root.Children()?.InsertAtTop(&v)?;
            self.panes.push((v, g));
        }
        self.root.SetOpacity(opacity)?;
        for (k, (v, g)) in self.panes.iter().enumerate() {
            let Some([x, y, w, h]) = rects.get(k).copied() else {
                v.SetIsVisible(false)?;
                continue;
            };
            let size = Vector2 { X: w, Y: h };
            v.SetIsVisible(true)?;
            v.SetOffset(Vector3 { X: x, Y: y, Z: 0.0 })?;
            v.SetSize(size)?;
            g.SetSize(size)?;
            g.SetCornerRadius(Vector2 { X: radius, Y: radius })?;
        }
        Ok(())
    }
}

/// 底板现在在哪（窗口里的物理像素）。返回 false = 这台电脑用不了，网页自己画
#[tauri::command]
pub fn deskbar_glass(window: WebviewWindow, rects: Vec<[f32; 4]>, radius: f32, opacity: f32) -> bool {
    if !allowed() {
        GLASS.with_borrow_mut(|g| {
            if let Some(g) = g {
                let _ = g.set(&[], 0.0, 0.0);
            }
        });
        return false;
    }
    let Some(hwnd) = window.app_handle().get_webview_window("deskbar").and_then(|w| w.hwnd().ok()) else { return false };
    let hwnd = HWND(hwnd.0);
    GLASS.with_borrow_mut(|g| {
        // 关掉再打开，窗口就换了一个
        if g.as_ref().is_none_or(|g| g.hwnd != hwnd.0 as isize) {
            *g = None;
            match build(hwnd) {
                Ok(n) => *g = Some(n),
                Err(e) => {
                    eprintln!("[deskbar] 亚克力用不了：{e}");
                    return false;
                }
            }
        }
        g.as_mut().is_some_and(|g| g.set(&rects, radius, opacity).is_ok())
    })
}
