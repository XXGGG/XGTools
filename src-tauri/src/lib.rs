mod dock_commands;
mod system_theme;
mod cursor_commands;
mod desktop_commands;
mod deskbar;
#[cfg(windows)]
mod deskbar_glass;
mod folder_icon_commands;
mod screenshot_commands;
mod ocr_commands;
// 截图吸附窗口:Windows 走 UIAutomation,别的系统换一份只吸附到窗口那一级的实现
#[cfg_attr(not(windows), path = "window_detect_mac.rs")]
mod window_detect;
mod translate_commands;
mod convert_commands;
mod record_commands;
// 录系统声音:只有 Windows(WASAPI 回环)做了,别的系统是个空壳
#[cfg_attr(not(windows), path = "audio_loopback_stub.rs")]
mod audio_loopback;
mod long_shot_stitch;
mod long_shot;
mod audio_commands;
mod font_sfnt;
mod font_license;
mod font_catalog;
mod font_commands;
mod font_apply;
mod window_effects;
mod taskbar_icon;
mod vault_commands;
mod vault_attach;
mod vault_history;
mod vault_trash;
mod vault_watch;
mod file_search_commands;
mod ocr_packs;
mod tray;

#[cfg(windows)]
mod icon_extractor;
#[cfg(target_os = "macos")]
mod mac_apps;

use tauri::Manager;

use std::thread;
use rdev::{listen, EventType};
use tauri::Emitter;

use std::sync::{Arc, Mutex};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

#[derive(serde::Serialize, Clone)]
struct InputPayload {
    event_type: String,
    key: String,
}

#[cfg_attr(target_os = "macos", allow(dead_code))]
fn init_input_listener(app: tauri::AppHandle) {
    thread::spawn(move || {
        if let Err(error) = listen(move |event| {
            let payload = match event.event_type {
                EventType::KeyPress(key) => Some(InputPayload {
                    event_type: "KeyPress".to_string(),
                    key: format!("{:?}", key),
                }),
                EventType::KeyRelease(key) => Some(InputPayload {
                    event_type: "KeyRelease".to_string(),
                    key: format!("{:?}", key),
                }),
                EventType::ButtonPress(btn) => Some(InputPayload {
                    event_type: "ButtonPress".to_string(),
                    key: format!("{:?}", btn),
                }),
                EventType::ButtonRelease(btn) => Some(InputPayload {
                    event_type: "ButtonRelease".to_string(),
                    key: format!("{:?}", btn),
                }),
                _ => None,
            };

            if let Some(p) = payload {
                let _ = app.emit("input-event", p);
            }
        }) {
            println!("Error: {:?}", error);
        }
    });
}

/// 无边框全屏：将窗口设为整个主显示器大小（覆盖任务栏）
pub(crate) fn fullscreen_borderless(window: &tauri::WebviewWindow) {
    use tauri::{PhysicalPosition, PhysicalSize};
    if let Ok(Some(monitor)) = window.primary_monitor() {
        let pos = monitor.position();
        let size = monitor.size();
        let _ = window.set_position(PhysicalPosition::new(pos.x, pos.y));
        let _ = window.set_size(PhysicalSize::new(size.width, size.height));
        // macOS 改尺寸时窗口是按「左下角不动」长高的,先摆位置再改大小,
        // 顶边会被顶到屏幕外面去(实测启动台跑到 y = -356,下半截露出底下的窗口)。改完再摆一次
        #[cfg(target_os = "macos")]
        let _ = window.set_position(PhysicalPosition::new(pos.x, pos.y));
    }
}

/*
  运行时建出来的窗口自己来关这个动画。

  录屏那圈框踩过：Windows 默认的开窗动画是**从中心放大**，
  于是框在头几帧是缩在选区**里面**的，一路长到选区外 ——
  而 gdigrab 抓的就是选区那块，那几帧原样录进了成品视频里
  （现象：视频开头有一圈边从内往外扩）。

  现在开录之前先把这个动画关掉，再等窗口真的贴到位才起 ffmpeg。
*/
/*
  让这个窗口「点了不抢焦点」。

  录屏那条控制条踩过：它建出来时不占焦点（不能把焦点从人家正在录的
  软件里抢走），于是变成一个非活动窗口 —— 而非活动窗口上的**第一下点击
  只用来激活它**，里面的按钮根本没收到。现象就是「点停止没反应，得点两下」。

  WS_EX_NOACTIVATE 是悬浮工具条的标准做法：窗口干脆永远不去抢激活，
  鼠标消息照样送进来，一下就是一下。
*/
#[tauri::command]
fn set_window_no_activate(window: tauri::WebviewWindow) {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::{
            GetWindowLongPtrW, SetWindowLongPtrW, GWL_EXSTYLE, WS_EX_NOACTIVATE,
        };
        if let Ok(h) = window.hwnd() {
            let hwnd = HWND(h.0);
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | WS_EX_NOACTIVATE.0 as isize);
        }
    }
    #[cfg(not(windows))]
    let _ = window;
}

#[tauri::command]
fn disable_window_transitions(window: tauri::WebviewWindow) {
    #[cfg(windows)]
    disable_dwm_transitions(&window);
    #[cfg(not(windows))]
    let _ = window;
}

/// 照搬 Snow-Shot：在截图窗口创建后禁用 DWM 过渡动画
#[cfg(windows)]
fn disable_dwm_transitions(window: &tauri::WebviewWindow) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_TRANSITIONS_FORCEDISABLED};

    if let Ok(hwnd) = window.hwnd() {
        let hwnd = HWND(hwnd.0);
        let disable: i32 = 1;
        unsafe {
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_TRANSITIONS_FORCEDISABLED,
                &disable as *const _ as *const _,
                std::mem::size_of::<i32>() as u32,
            );
        }
    }
}


/// 把窗口抬到菜单栏之上(NSScreenSaverWindowLevel = 1000)
#[cfg(target_os = "macos")]
fn mac_raise_above_menu_bar(win: &tauri::WebviewWindow) {
    use objc2::msg_send;
    use objc2::runtime::AnyObject;
    let Ok(ns) = win.ns_window() else { return };
    let ns = ns as *mut AnyObject;
    if ns.is_null() {
        return;
    }
    let level: isize = 1000;
    // NSWindow 的方法只准在主线程调
    let addr = ns as usize;
    let _ = win.run_on_main_thread(move || unsafe {
        let ns = addr as *mut AnyObject;
        let _: () = msg_send![ns, setLevel: level];
    });
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .manage(ocr_commands::OcrState {
            ocr: std::sync::Mutex::new(None),
            packs: std::sync::Mutex::new(Vec::new()),
            initializing: std::sync::atomic::AtomicBool::new(false),
        })
        .manage(window_detect::ComThread::spawn())
        .manage(vault_watch::VaultWatch::default())
        .manage(convert_commands::ConvertState {
            cancel_flags: std::sync::Mutex::new(std::collections::HashMap::new()),
        })
        .manage(record_commands::RecordState::default())
        .manage(long_shot::LongShotState::default())
        .plugin(tauri_plugin_store::Builder::new().build())
        .plugin(tauri_plugin_autostart::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        // 自动更新：去 GitHub Releases 的 latest.json 看有没有新版（见 tauri.conf.json 的 plugins.updater）
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_fs::init())
        // 系统级拖出：把音频直接拖进 Godot 这类软件（HTML5 拖拽拖不出窗口）
        .plugin(tauri_plugin_drag::init())
        .invoke_handler(tauri::generate_handler![
            // 窗口背景特效(云母/亚克力/模糊)
            desktop_commands::desktop_icons_visible,
            desktop_commands::desktop_icons_set,
            desktop_commands::shell_open_path,
            desktop_commands::file_icon,
            // 桌面底部的 Dock 栏
            taskbar_icon::taskbar_is_light,
            deskbar::deskbar_start,
            deskbar::deskbar_zone,
            deskbar::deskbar_targets,
            deskbar::deskbar_folder,
            #[cfg(windows)]
            deskbar_glass::deskbar_glass,
            deskbar::deskbar_peek,
            deskbar::deskbar_backdrop,
            deskbar::deskbar_open,
            deskbar::deskbar_site,
            system_theme::system_theme_is_dark,
            system_theme::system_theme_set,
            cursor_commands::cursor_status,
            cursor_commands::cursor_apply,
            cursor_commands::cursor_restore,
            window_effects::set_window_effect,
            window_effects::set_window_corners,
            // 托盘菜单(自绘窗口,不是系统原生菜单 —— 见 tray.rs 顶部)
            tray::anchor_tray_menu,
            tray::hide_tray_menu,
            tray::tray_show_main,
            tray::tray_toggle_dock,
            tray::tray_open_palette,
            tray::tray_open_translate,
            tray::tray_screenshot,
            tray::tray_record,
            tray::tray_force_close_overlays,
            tray::reload_screenshot_window,
            tray::tray_quit,
            // 全盘文件搜索(每个平台一个后端,见 file_search_commands.rs)
            file_search_commands::file_search_status,
            file_search_commands::file_search,
            // Markdown 工作区
            vault_watch::watch_vault,
            vault_trash::vault_trash_list,
            vault_trash::vault_trash_restore,
            vault_trash::vault_trash_purge,
            vault_attach::vault_attach_bytes,
            vault_attach::vault_attach_file,
            vault_attach::vault_find_orphan_images,
            vault_history::vault_snapshot,
            vault_history::vault_history_list,
            vault_history::vault_history_read,
            vault_history::vault_history_clear,
            vault_commands::vault_list,
            vault_commands::vault_read,
            vault_commands::vault_write,
            vault_commands::vault_create,
            vault_commands::vault_rename,
            vault_commands::vault_move,
            vault_commands::vault_delete,
            vault_commands::vault_reveal,
            vault_commands::vault_file_info,
            vault_commands::save_export,
            vault_commands::vault_search,
            vault_commands::vault_backlinks,
            // Dock commands
            dock_commands::get_apps,
            dock_commands::save_apps,
            dock_commands::launch_app,
            dock_commands::extract_icon,
            dock_commands::resolve_lnk,
            dock_commands::get_apps_dir,
            dock_commands::scan_start_menu,
            dock_commands::get_start_menu_cache,
            dock_commands::extract_start_menu_icon,
            dock_commands::save_start_menu_cache,
            dock_commands::get_settings,
            dock_commands::save_settings,
            dock_commands::update_shortcut,
            dock_commands::pause_shortcuts,
            dock_commands::update_all_shortcuts,
            dock_commands::shortcut_status,
            dock_commands::refresh_all_icons,
            dock_commands::update_acrylic,
            dock_commands::save_custom_icon,
            dock_commands::get_custom_icons,
            dock_commands::delete_custom_icon,
            dock_commands::rename_custom_icon,
            folder_icon_commands::apply_folder_icon,
            folder_icon_commands::reset_folder_icon,
            folder_icon_commands::refresh_icons,
            // Screenshot commands
            screenshot_commands::get_cursor_position,
            screenshot_commands::capture_screen,
            screenshot_commands::get_monitor_info,
            screenshot_commands::copy_screenshot_to_clipboard,
            screenshot_commands::copy_rgba_to_clipboard,
            screenshot_commands::save_screenshot,
            screenshot_commands::save_screenshot_to_path,
            screenshot_commands::save_screenshot_file,
            screenshot_commands::default_screenshot_dir,
            screenshot_commands::cleanup_temp_screenshot,
            // OCR commands
            ocr_commands::ocr_init,
            ocr_commands::ocr_detect,
            ocr_commands::ocr_release,
            // Window detection
            window_detect::init_ui_elements,
            window_detect::init_ui_elements_cache,
            window_detect::get_element_from_position,
            window_detect::get_visible_windows,
            // Translate
            translate_commands::translate,
            translate_commands::sync_source_edit,
            translate_commands::ai_complete,
            translate_commands::ollama_call,
            translate_commands::gpu_vram,
            // 截图识字语言包
            ocr_packs::ocr_packs_list,
            ocr_packs::ocr_pack_install,
            ocr_packs::ocr_pack_remove,
            translate_commands::download_to_appdata,
            translate_commands::list_models,
            // Convert
            convert_commands::detect_file_type,
            convert_commands::probe_file,
            convert_commands::convert_image,
            convert_commands::convert_media,
            convert_commands::scan_folder,
            convert_commands::get_ffmpeg_path,
            convert_commands::check_ffmpeg,
            convert_commands::download_ffmpeg,
            convert_commands::cancel_convert,
            convert_commands::resolve_output_dir,
            // 录屏
            record_commands::start_recording,
            record_commands::stop_recording,
            record_commands::cancel_recording,
            record_commands::recording_status,
            record_commands::recording_to_gif,
            record_commands::recording_has_audio,
            record_commands::set_recording_audio,
            record_commands::drop_audio_backup,
            record_commands::reveal_in_explorer,
            long_shot::start_long_shot,
            long_shot::stop_long_shot,
            long_shot::long_shot_manual,
            long_shot::take_long_shot,
            long_shot::cancel_long_shot,
            audio_commands::audio_list_dir,
            audio_commands::audio_allow_dir,
            audio_commands::audio_export,
            audio_commands::audio_classify,
            audio_commands::audio_copy_into,
            audio_commands::audio_make_dir,
            audio_commands::audio_rename,
            audio_commands::audio_list_deep,
            audio_commands::audio_move,
            font_commands::font_scan,
            font_apply::font_apply,
            font_apply::font_photocraft_linked,
            font_apply::font_photocraft_link,
            font_apply::font_affinity_script,
            font_commands::font_set_enabled,
            font_commands::font_uninstall,
            font_commands::font_trash_list,
            font_commands::font_trash_restore,
            font_commands::font_trash_purge,
            font_commands::font_catalog,
            font_commands::font_install,
            font_commands::font_coverage,
            font_commands::font_missing,
            font_commands::font_allow_files,
            disable_window_transitions,
            set_window_no_activate,
            // 动态壁纸 / 定时屏保
        ])
        .setup(|app| {
            // --- Input listener (for key visualizer) ---
            // macOS 先不开:rdev 0.5 在后台线程里查键盘布局(TISGetInputSourceProperty),
            // macOS 14 起这个调用只准在主线程,一按键整个程序就崩。按键显示要在 Mac 上用,
            // 得换成自己的 CGEventTap(只认键码、不查布局),另做
            #[cfg(not(target_os = "macos"))]
            init_input_listener(app.handle().clone());

            // --- System Tray ---
            // 菜单是自绘的小窗口,不是系统原生菜单 —— 原生那套在 Windows 上
            // 会被任务栏挡住,而位置归系统管改不了。详见 tray.rs。
            tray::setup(app.handle())?;
            // 任务栏 / 托盘图标跟着任务栏深浅色:深色用白口袋、浅色用黑口袋
            taskbar_icon::start(app.handle());

            // --- Ensure app data directory exists (for Dock) ---
            let app_dir = app.path().app_data_dir()?;
            if !app_dir.exists() {
                std::fs::create_dir_all(&app_dir)?;
            }
            let icons_dir = app_dir.join("icons");
            if !icons_dir.exists() {
                std::fs::create_dir_all(&icons_dir)?;
            }
            let apps_file = app_dir.join("apps.json");
            if !apps_file.exists() {
                std::fs::write(&apps_file, "[]")?;
            }

            // --- Read dock settings ---
            let dock_settings = {
                let settings_file = app_dir.join(dock_commands::DOCK_SETTINGS_FILE);
                if settings_file.exists() {
                    std::fs::read_to_string(&settings_file)
                        .ok()
                        .and_then(|content| serde_json::from_str::<dock_commands::Settings>(&content).ok())
                } else {
                    None
                }
            };
            let settings_ref = dock_settings.as_ref();

            // --- Apply window vibrancy effect on dock window ---
            #[cfg(windows)]
            if let Some(win) = app.get_webview_window("dock") {
                use window_vibrancy::apply_acrylic;
                let (r, g, b, a) = settings_ref
                    .map(|s| (s.acrylic_r, s.acrylic_g, s.acrylic_b, s.acrylic_a))
                    .unwrap_or((0, 0, 0, 180));
                let _ = apply_acrylic(&win, Some((r, g, b, a)));
            }

            #[cfg(target_os = "macos")]
            if let Some(win) = app.get_webview_window("dock") {
                use window_vibrancy::{apply_vibrancy, NSVisualEffectMaterial, NSVisualEffectState};
                // 深色材质,和 Windows 那边默认的黑色亚克力一个意思
                let _ = win.set_theme(Some(tauri::Theme::Dark));
                let _ = apply_vibrancy(&win, NSVisualEffectMaterial::HudWindow, Some(NSVisualEffectState::Active), None);
            }

            // macOS:普通的置顶窗口层级比菜单栏低,截图遮罩 / 启动台铺满屏幕时顶上那条菜单栏
            // 会压在它们上面。抬到屏保那一层(和系统截图工具一样),整块屏都归它们
            #[cfg(target_os = "macos")]
            for label in ["screenshot", "dock"] {
                if let Some(win) = app.get_webview_window(label) {
                    mac_raise_above_menu_bar(&win);
                }
            }

            // --- 截图窗口：禁用 DWM 过渡动画（照搬 Snow-Shot） ---
            #[cfg(windows)]
            if let Some(win) = app.get_webview_window("screenshot") {
                disable_dwm_transitions(&win);
                let _ = win.hide();
            }

            // --- Global Shortcuts ---

            // 1. 读取 Dock 快捷键（从 Dock settings.json）
            let dock_shortcut_str = settings_ref
                .map(|s| s.shortcut.clone())
                .unwrap_or_else(|| "Ctrl+Alt+W".to_string());

            let dock_shortcut = dock_commands::parse_shortcut_str(&dock_shortcut_str)
                .unwrap_or_else(|_| {
                    use tauri_plugin_global_shortcut::{Code, Modifiers, Shortcut};
                    Shortcut::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::KeyW)
                });

            // 2. 读取截图/截图翻译快捷键（从 tauri-plugin-store 的 settings.json）
            let store_file = app_dir.join("settings.json");
            let store_json: Option<serde_json::Value> = if store_file.exists() {
                std::fs::read_to_string(&store_file)
                    .ok()
                    .and_then(|c| serde_json::from_str(&c).ok())
            } else {
                None
            };

            let screenshot_shortcut_str = store_json.as_ref()
                .and_then(|v| v.get("screenshot_shortcut"))
                .and_then(|v| v.as_str())
                .unwrap_or("Ctrl+Alt+A");

            let screenshot_shortcut = dock_commands::parse_shortcut_str(screenshot_shortcut_str)
                .unwrap_or_else(|_| {
                    use tauri_plugin_global_shortcut::{Code, Modifiers, Shortcut};
                    Shortcut::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::KeyA)
                });

            let screenshot_translate_enabled = store_json.as_ref()
                .and_then(|v| v.get("screenshot_translate_enabled"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false);

            // 命令面板:默认 Ctrl+Alt+Space。
            // 这个默认值是试出来的,另外两个"看着更顺手"的都不能用:
            //   Ctrl+Space —— Windows 上中英文输入法切换的默认键。抢过来会让人
            //                 以为输入法坏了,而且根本想不到是被这里占的。
            //   Alt+Space  —— 系统菜单。实测按下去弹的是系统菜单不是面板;
            //                 PowerToys Run 能用它是因为走低层键盘钩子,
            //                 而 Tauri 用的是 RegisterHotKey,抢不过系统。
            // 和启动台一样,关掉时就不注册,不占用这个组合。
            let palette_enabled = store_json.as_ref()
                .and_then(|v| v.get("palette_enabled"))
                .and_then(|v| v.as_bool())
                .unwrap_or(true);

            let palette_shortcut = if palette_enabled {
                store_json.as_ref()
                    .and_then(|v| v.get("palette_shortcut"))
                    .and_then(|v| v.as_str())
                    .or(Some("Ctrl+Alt+Space"))
                    .and_then(|s| dock_commands::parse_shortcut_str(s).ok())
            } else {
                None
            };

            // 翻译面板:同一个面板,唤起时直接进翻译形态。
            // 它有自己的开关,面板整个关掉时也跟着关(同一个窗口,面板没了它也无从唤起)。
            let palette_translate_enabled = store_json.as_ref()
                .and_then(|v| v.get("palette_translate_enabled"))
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let palette_translate_shortcut = if palette_enabled && palette_translate_enabled {
                // 从没设过 = 用默认 Ctrl+Alt+E
                let s = store_json.as_ref()
                    .and_then(|v| v.get("palette_translate_shortcut"))
                    .map(|v| v.as_str().unwrap_or("").to_string())
                    .unwrap_or_else(|| "Ctrl+Alt+E".to_string());
                Some(s)
                    .filter(|s| !s.trim().is_empty())
                    .and_then(|s| dock_commands::parse_shortcut_str(&s).ok())
            } else {
                None
            };

            // 录屏。默认 Ctrl+Alt+R（Record），和截图那两个排在一起
            let record_enabled = store_json.as_ref()
                .and_then(|v| v.get("record_enabled"))
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let record_shortcut = if record_enabled {
                dock_commands::parse_shortcut_str(
                    store_json.as_ref()
                        .and_then(|v| v.get("record_shortcut"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("Ctrl+Alt+R"),
                ).ok()
            } else {
                None
            };

            // 翻译页:直接打开主界面的翻译页。默认 Ctrl+Alt+T(Translate),
            // 和 A 截图 / R 录屏 / W 启动台 / E 翻译面板都不冲突。有自己的开关。
            let translate_page_enabled = store_json.as_ref()
                .and_then(|v| v.get("translate_page_enabled"))
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let translate_page_shortcut = if translate_page_enabled {
                // 从没设过 = 用默认;设成空串 = 明确不要
                let s = store_json.as_ref()
                    .and_then(|v| v.get("translate_page_shortcut"))
                    .map(|v| v.as_str().unwrap_or("").to_string())
                    .unwrap_or_else(|| "Ctrl+Alt+T".to_string());
                Some(s)
                    .filter(|s| !s.trim().is_empty())
                    .and_then(|s| dock_commands::parse_shortcut_str(&s).ok())
            } else {
                None
            };

            let screenshot_translate_shortcut = if screenshot_translate_enabled {
                store_json.as_ref()
                    .and_then(|v| v.get("screenshot_translate_shortcut"))
                    .and_then(|v| v.as_str())
                    .and_then(|s| dock_commands::parse_shortcut_str(s).ok())
            } else {
                None
            };

            // 3. 创建共享快捷键绑定
            let bindings = Arc::new(Mutex::new(dock_commands::ShortcutBindings {
                dock: Some(dock_shortcut),
                screenshot: Some(screenshot_shortcut),
                screenshot_translate: screenshot_translate_shortcut,
                palette: palette_shortcut,
                palette_translate: palette_translate_shortcut,
                record: record_shortcut,
                translate_page: translate_page_shortcut,
            }));
            app.manage(bindings.clone());

            // 4. 注册快捷键 handler（通过 Arc<Mutex<>> 动态派发）
            let bindings_ref = bindings.clone();
            app.handle().plugin(
                tauri_plugin_global_shortcut::Builder::new()
                    .with_handler(move |app, shortcut, event| {
                        // 仿 Snow-Shot: 只在 Released 时触发（防长按重复触发）
                        if event.state() != ShortcutState::Released {
                            return;
                        }

                        #[cfg(windows)]
                        {
                            use winapi::um::winuser::{keybd_event, KEYEVENTF_KEYUP, VK_MENU, VK_CONTROL};
                            unsafe {
                                keybd_event(VK_MENU as u8, 0, KEYEVENTF_KEYUP, 0);
                                keybd_event(VK_CONTROL as u8, 0, KEYEVENTF_KEYUP, 0);
                            }
                        }

                        let b = bindings_ref.lock().unwrap();
                        if b.screenshot.as_ref() == Some(shortcut) {
                            let _ = app.emit("execute-screenshot", ());
                        } else if b.screenshot_translate.as_ref() == Some(shortcut) {
                            let _ = app.emit("execute-screenshot-translate", ());
                        } else if b.record.as_ref() == Some(shortcut) {
                            let _ = app.emit("execute-record", ());
                        } else if b.palette.as_ref() == Some(shortcut) {
                            if let Some(win) = app.get_webview_window("palette") {
                                // 定位和 show 都交给窗口里的 JS 做 ——
                                // 面板要落在鼠标所在的那块屏幕上,而且高度随结果条数变,
                                // 先 show 再摆位会闪一下。隐藏的 webview 照样能执行 eval。
                                let _ = win.eval("window.__togglePalette && window.__togglePalette()");
                            }
                        } else if b.palette_translate.as_ref() == Some(shortcut) {
                            if let Some(win) = app.get_webview_window("palette") {
                                let _ = win.eval("window.__togglePalette && window.__togglePalette('translate')");
                            }
                        } else if b.translate_page.as_ref() == Some(shortcut) {
                            tray::open_translate(app);
                        } else if b.dock.as_ref() == Some(shortcut) {
                            if let Some(win) = app.get_webview_window("dock") {
                                // 先摆好位置(窗口还藏着,摆位不会闪),然后**只喊一声**。
                                // 不在这里 show —— 显示与否是前端那个 __toggleDock 的事。
                                // 以前这儿有 show() + set_focus(),结果前端决定"不显示"时
                                // 窗口照样被显示出来,状态就此对不上,再也切不回去。
                                fullscreen_borderless(&win);
                                let _ = win.eval("window.__toggleDock && window.__toggleDock()");
                            }
                        }
                    })
                    .build(),
            )?;

            // 5. 注册所有快捷键（失败时先 unregister 再重试一次，仍失败则通知前端）
            let gs = app.global_shortcut();
            let mut failed_shortcuts: Vec<String> = Vec::new();

            let try_register = |shortcut, name: &str, failed: &mut Vec<String>| {
                if let Err(_) = gs.register(shortcut) {
                    // 可能是上次实例没干净退出，先 unregister 再重试
                    let _ = gs.unregister(shortcut);
                    if let Err(e) = gs.register(shortcut) {
                        eprintln!("Failed to register {name} shortcut: {e}");
                        failed.push(name.to_string());
                    }
                }
            };

            try_register(dock_shortcut, "dock", &mut failed_shortcuts);
            try_register(screenshot_shortcut, "screenshot", &mut failed_shortcuts);
            if let Some(sc) = screenshot_translate_shortcut {
                try_register(sc, "screenshot_translate", &mut failed_shortcuts);
            }
            // 命令面板。**加新快捷键要改三个地方**:读配置、放进 bindings、在这里注册。
            // 漏掉这一条的后果很难查:bindings 里有它,所以分发逻辑看着是对的,
            // 但系统层压根没登记过这个键,按下去走的是 Windows 自己的处理
            // (Alt+Space 就会弹出窗口的系统菜单)。
            if let Some(sc) = palette_shortcut {
                try_register(sc, "palette", &mut failed_shortcuts);
            }
            if let Some(sc) = palette_translate_shortcut {
                try_register(sc, "palette_translate", &mut failed_shortcuts);
            }
            if let Some(sc) = record_shortcut {
                try_register(sc, "record", &mut failed_shortcuts);
            }
            if let Some(sc) = translate_page_shortcut {
                try_register(sc, "translate_page", &mut failed_shortcuts);
            }

            // 通知前端有哪些快捷键注册失败
            if !failed_shortcuts.is_empty() {
                let app_handle = app.handle().clone();
                let failed = failed_shortcuts.clone();
                // 延迟发送，等前端 ready
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_secs(2));
                    let _ = app_handle.emit("shortcut-register-failed", failed);
                });

                /*
                  注册失败不能就此认命。

                  典型场景是两个实例同开(开发时 dev 版和安装版一起跑):后起的那个
                  抢不到键,以前就一直哑着,直到重启。占着键的那个实例一退出,
                  这里的重试就把键拿回来了。

                  每轮都从 bindings 重新读要注册的键,不用当初失败的那份快照 ——
                  用户这期间可能在设置里改过键,照旧注册就会多出一个没人要的组合。
                  间隔从 5 秒翻倍到 60 秒封顶,最多跑两小时。
                */
                let app_retry = app.handle().clone();
                let bindings_retry = bindings.clone();
                std::thread::spawn(move || {
                    let mut wait = 5u64;
                    for _ in 0..120 {
                        std::thread::sleep(std::time::Duration::from_secs(wait));
                        let wanted: Vec<tauri_plugin_global_shortcut::Shortcut> = {
                            let b = bindings_retry.lock().unwrap();
                            [b.dock, b.screenshot, b.screenshot_translate, b.palette, b.palette_translate, b.record, b.translate_page]
                                .into_iter()
                                .flatten()
                                .collect()
                        };
                        let gs = app_retry.global_shortcut();
                        let mut still_missing = false;
                        for sc in wanted {
                            if gs.is_registered(sc) {
                                continue;
                            }
                            if gs.register(sc).is_err() {
                                still_missing = true;
                            }
                        }
                        if !still_missing {
                            let _ = app_retry.emit("shortcut-register-recovered", ());
                            break;
                        }
                        wait = (wait * 2).min(60);
                    }
                });
            }

            Ok(())
        })
        .on_window_event(|window, event| {
            /*
              托盘菜单的第二道保险。

              它自己那套「失焦就收」在抢不到前台时不会触发(见 tray.rs 的 watch_focus)。
              万一那道保险也没兜住,只要用户点回我们任何一扇窗口,就把它收掉 ——
              一张赶不走的卡片浮在最上层,是这个应用里最让人火大的状态。
            */
            if let tauri::WindowEvent::Focused(true) = event {
                if window.label() != "tray-menu" {
                    if let Some(w) = window.app_handle().get_webview_window("tray-menu") {
                        let _ = w.hide();
                    }
                }
            }
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                let label = window.label();
                if label == "main" || label == "screenshot" {
                    // 主窗口和截图窗口不真正关闭，只是隐藏
                    api.prevent_close();
                    window.hide().unwrap();
                }
            }
        })
        .build(tauri::generate_context!())
        .expect("error while running tauri application")
        .run(|app, event| {
            // 主窗口关闭只是隐藏(托盘应用),所以录屏不能挂在 CloseRequested 上收 ——
            // 那样最小化到托盘就把正在录的那段掐了。只在进程真正退出时收。
            if let tauri::RunEvent::Exit = event {
                record_commands::shutdown(app);
            }
        });
}
