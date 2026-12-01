use serde::{Deserialize, Serialize};
use tauri::ipc::Response;

#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct MonitorInfo {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// 获取当前鼠标绝对坐标
#[tauri::command]
pub fn get_cursor_position(app: tauri::AppHandle) -> Result<(i32, i32), String> {
    #[cfg(windows)]
    {
        let _ = app;
        use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
        use windows::Win32::Foundation::POINT;
        let mut pt = POINT { x: 0, y: 0 };
        unsafe {
            GetCursorPos(&mut pt).map_err(|e| format!("GetCursorPos failed: {}", e))?;
        }
        Ok((pt.x, pt.y))
    }
    // 别的系统交给 Tauri 问(物理像素,和 Windows 那边同一个坐标系)
    #[cfg(not(windows))]
    {
        let p = app.cursor_position().map_err(|e| e.to_string())?;
        Ok((p.x.round() as i32, p.y.round() as i32))
    }
}

/// 显示器的位置和大小,一律换成**物理像素**(前端拿它跟截图像素、PhysicalPosition 对齐)。
/// xcap 在 Windows 上给的本来就是物理像素;在 macOS 上给的是逻辑点(Retina 屏差两倍),要乘缩放
fn physical(m: &xcap::Monitor) -> (i32, i32, u32, u32) {
    #[cfg(target_os = "macos")]
    {
        let sf = m.scale_factor() as f64;
        return (
            (m.x() as f64 * sf).round() as i32,
            (m.y() as f64 * sf).round() as i32,
            (m.width() as f64 * sf).round() as u32,
            (m.height() as f64 * sf).round() as u32,
        );
    }
    #[allow(unreachable_code)]
    (m.x(), m.y(), m.width(), m.height())
}

/// 截取主显示器，返回 RGBA 原始像素 + 头部24字节(含显示器信息)
/// 格式: [img_w:u32][img_h:u32][mon_x:i32][mon_y:i32][mon_w:u32][mon_h:u32][rgba_pixels...]
/// 一次 IPC 同时返回截图数据和显示器信息，省掉额外的 get_monitor_info 调用
#[tauri::command]
pub async fn capture_screen() -> Result<Response, String> {
    tokio::task::spawn_blocking(|| {
        use xcap::Monitor;

        let monitors = Monitor::all().map_err(|e| format!("Failed to enumerate monitors: {}", e))?;
        let monitor = monitors
            .into_iter()
            .find(|m| m.is_primary())
            .or_else(|| Monitor::all().ok()?.into_iter().next())
            .ok_or_else(|| "No monitors found".to_string())?;

        // 先获取显示器信息
        let (mon_x, mon_y, mon_w, mon_h) = physical(&monitor);

        let img = monitor
            .capture_image()
            .map_err(|e| format!("Failed to capture: {}", e))?;

        let img_w = img.width();
        let img_h = img.height();
        let rgba = img.into_raw();

        // 头部 24 字节，后面紧跟 RGBA 像素
        let mut buf = Vec::with_capacity(24 + rgba.len());
        buf.extend_from_slice(&img_w.to_le_bytes());
        buf.extend_from_slice(&img_h.to_le_bytes());
        buf.extend_from_slice(&mon_x.to_le_bytes());
        buf.extend_from_slice(&mon_y.to_le_bytes());
        buf.extend_from_slice(&mon_w.to_le_bytes());
        buf.extend_from_slice(&mon_h.to_le_bytes());
        buf.extend_from_slice(&rgba);

        Ok(Response::new(buf))
    })
    .await
    .map_err(|e| format!("Task join error: {}", e))?
}

/// 获取主显示器信息
#[tauri::command]
pub async fn get_monitor_info() -> Result<MonitorInfo, String> {
    tokio::task::spawn_blocking(|| {
        use xcap::Monitor;

        let monitors = Monitor::all().map_err(|e| format!("Failed to enumerate monitors: {}", e))?;
        let monitor = monitors
            .into_iter()
            .find(|m| m.is_primary())
            .or_else(|| Monitor::all().ok()?.into_iter().next())
            .ok_or_else(|| "No monitors found".to_string())?;

        let (x, y, width, height) = physical(&monitor);
        Ok(MonitorInfo { x, y, width, height })
    })
    .await
    .map_err(|e| format!("Task join error: {}", e))?
}

/// 复制截图区域到剪贴板（接收完整 PNG + 选区坐标）
#[tauri::command]
pub async fn copy_screenshot_to_clipboard(
    image_path: String,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
) -> Result<(), String> {
    tokio::task::spawn_blocking(move || {
        let img = image::open(&image_path)
            .map_err(|e| format!("Failed to open image: {}", e))?;
        let cropped = img.crop_imm(x, y, width, height);
        let rgba = cropped.to_rgba8();

        let mut clipboard = arboard::Clipboard::new()
            .map_err(|e| format!("Failed to open clipboard: {}", e))?;

        let img_data = arboard::ImageData {
            width: rgba.width() as usize,
            height: rgba.height() as usize,
            bytes: rgba.as_raw().into(),
        };

        clipboard
            .set_image(img_data)
            .map_err(|e| format!("Failed to set clipboard image: {}", e))?;

        Ok(())
    })
    .await
    .map_err(|e| format!("Task join error: {}", e))?
}

/// 从 RGBA 像素数据复制到剪贴板（CF_DIB 格式，Windows 原生位图）
/// 接收二进制 body：[width:u32_le][height:u32_le][rgba_pixels...]
#[tauri::command]
pub async fn copy_rgba_to_clipboard(
    request: tauri::ipc::Request<'_>,
) -> Result<(), String> {
    let raw = match request.body() {
        tauri::ipc::InvokeBody::Raw(data) => data.clone(),
        _ => return Err("Expected raw binary data".to_string()),
    };

    if raw.len() < 8 {
        return Err("Data too short".to_string());
    }

    let width = u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]) as usize;
    let height = u32::from_le_bytes([raw[4], raw[5], raw[6], raw[7]]) as usize;
    let rgba_data = &raw[8..];

    let expected = width * height * 4;
    if rgba_data.len() < expected {
        return Err(format!(
            "RGBA data size mismatch: expected {} ({}x{}x4), got {}",
            expected, width, height, rgba_data.len()
        ));
    }

    let rgba_data = rgba_data[..expected].to_vec();
    let w = width;
    let h = height;

    tokio::task::spawn_blocking(move || {
        let mut clipboard = arboard::Clipboard::new()
            .map_err(|e| format!("Failed to open clipboard: {}", e))?;

        let img_data = arboard::ImageData {
            width: w,
            height: h,
            bytes: rgba_data.into(),
        };

        clipboard
            .set_image(img_data)
            .map_err(|e| format!("Failed to set clipboard image: {}", e))?;

        Ok(())
    })
    .await
    .map_err(|e| format!("Task join error: {}", e))?
}

/// 保存截图到文件
#[tauri::command]
pub async fn save_screenshot(
    image_path: String,
    save_path: String,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
) -> Result<(), String> {
    tokio::task::spawn_blocking(move || {
        let img = image::open(&image_path)
            .map_err(|e| format!("Failed to open image: {}", e))?;
        let cropped = img.crop_imm(x, y, width, height);
        cropped
            .save(&save_path)
            .map_err(|e| format!("Failed to save image: {}", e))?;
        Ok(())
    })
    .await
    .map_err(|e| format!("Task join error: {}", e))?
}

/// 直接从 PNG 二进制数据保存到指定路径
#[tauri::command]
pub async fn save_screenshot_to_path(data: Vec<u8>, path: String) -> Result<(), String> {
    tokio::task::spawn_blocking(move || {
        std::fs::write(&path, &data).map_err(|e| format!("Failed to save: {}", e))
    })
    .await
    .map_err(|e| format!("Task join error: {}", e))?
}

/// 截图默认存哪：桌面（2026-10-12 用户要求，原来是「下载\Screenshots」）。
///
/// 保存走的是系统对话框，这个值是给它当**默认落点**用的 —— 不给的话对话框
/// 每次开在系统上次用过的地方，截个图还要自己翻目录。
#[tauri::command]
pub async fn default_screenshot_dir() -> Result<String, String> {
    tokio::task::spawn_blocking(|| {
        let dir = dirs::desktop_dir()
            .or_else(dirs::download_dir)
            .ok_or("Cannot find desktop dir")?;
        std::fs::create_dir_all(&dir).map_err(|e| format!("Failed to create dir: {e}"))?;
        Ok(dir.to_string_lossy().to_string())
    })
    .await
    .map_err(|e| format!("Task join error: {e}"))?
}

/// 快速保存截图到桌面（2026-10-12 用户要求截图、录屏、GIF 默认都落桌面，好找）。
/// 找不到桌面才退回下载夹。
#[tauri::command]
pub async fn save_screenshot_file(data: Vec<u8>, filename: String) -> Result<String, String> {
    tokio::task::spawn_blocking(move || {
        let dir = dirs::desktop_dir()
            .or_else(dirs::download_dir)
            .ok_or("Cannot find desktop dir")?;
        std::fs::create_dir_all(&dir).map_err(|e| format!("Failed to create dir: {}", e))?;
        let path = dir.join(&filename);
        std::fs::write(&path, &data).map_err(|e| format!("Failed to save: {}", e))?;
        Ok(path.to_string_lossy().to_string())
    })
    .await
    .map_err(|e| format!("Task join error: {}", e))?
}

/// 清理临时截图文件
#[tauri::command]
pub async fn cleanup_temp_screenshot(image_path: String) -> Result<(), String> {
    if image_path.contains("xgtools_capture_") {
        let _ = std::fs::remove_file(&image_path);
    }
    Ok(())
}

