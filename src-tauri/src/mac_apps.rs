//! macOS 上「应用」相关的几件小事:扫出装了哪些 .app、取 .app 的图标、打开东西。
//!
//! 对应 Windows 那边的 icon_extractor.rs(从 exe 抠图标、解析 .lnk)。
//! macOS 的应用是一个 `XXX.app` 文件夹,图标是里面 Resources 下的一张 .icns,
//! 名字写在 Info.plist 的 CFBundleIconFile 里。转 PNG 交给系统自带的 `sips`,
//! 不额外引依赖。

use base64::Engine;
use std::path::{Path, PathBuf};
use std::process::Command;

/// 从 Info.plist 里读一个字符串字段。plutil 是系统自带的,二进制 / XML 两种 plist 都认
fn plist_value(app: &Path, key: &str) -> Option<String> {
    let plist = app.join("Contents/Info.plist");
    let out = Command::new("/usr/bin/plutil")
        .args(["-extract", key, "raw", "-o", "-"])
        .arg(&plist)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!s.is_empty()).then_some(s)
}

/// .app 里那张 .icns 的位置
fn icns_of(app: &Path) -> Option<PathBuf> {
    let res = app.join("Contents/Resources");
    if let Some(name) = plist_value(app, "CFBundleIconFile") {
        let p = res.join(&name);
        if p.exists() {
            return Some(p);
        }
        let p = res.join(format!("{name}.icns"));
        if p.exists() {
            return Some(p);
        }
    }
    // 新一点的应用只写 CFBundleIconName(图标在 Assets.car 里),退而求其次找 AppIcon.icns
    let fallback = res.join("AppIcon.icns");
    if fallback.exists() {
        return Some(fallback);
    }
    std::fs::read_dir(&res).ok()?.flatten().map(|e| e.path()).find(|p| {
        p.extension().is_some_and(|e| e == "icns")
    })
}

/// 应用的显示名:优先 CFBundleDisplayName / CFBundleName,都没有就用文件夹名
pub fn app_name(app: &Path) -> String {
    plist_value(app, "CFBundleDisplayName")
        .or_else(|| plist_value(app, "CFBundleName"))
        .unwrap_or_else(|| {
            app.file_stem().unwrap_or_default().to_string_lossy().to_string()
        })
}

/// 取一个 .app 的图标,存一份 PNG 到 `icons_dir`,返回 data URI(和 Windows 版同一个格式)
pub fn app_icon(path: &str, icons_dir: &Path) -> Result<String, String> {
    let app = Path::new(path);
    let icns = icns_of(app).ok_or_else(|| format!("{path} 里没找到图标"))?;
    std::fs::create_dir_all(icons_dir).map_err(|e| e.to_string())?;
    let stem = app.file_stem().unwrap_or_default().to_string_lossy().to_string();
    let out = icons_dir.join(format!("{stem}.png"));
    let st = Command::new("/usr/bin/sips")
        .args(["-s", "format", "png", "-Z", "256"])
        .arg(&icns)
        .arg("--out")
        .arg(&out)
        .output()
        .map_err(|e| format!("跑 sips 失败: {e}"))?;
    if !st.status.success() || !out.exists() {
        return Err(format!("图标转换失败: {}", String::from_utf8_lossy(&st.stderr)));
    }
    let bytes = std::fs::read(&out).map_err(|e| e.to_string())?;
    Ok(format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    ))
}

/// 扫一个目录下的 .app(不钻进 .app 里面,也不钻太深)
fn scan(dir: &Path, depth: u32, out: &mut Vec<PathBuf>) {
    if depth > 2 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.extension().is_some_and(|x| x == "app") {
            out.push(p);
        } else if p.is_dir() && !p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.')) {
            scan(&p, depth + 1, out);
        }
    }
}

/// 装了哪些应用:/Applications、~/Applications、系统自带的 /System/Applications
pub fn installed_apps() -> Vec<PathBuf> {
    let mut dirs = vec![
        PathBuf::from("/Applications"),
        PathBuf::from("/System/Applications"),
    ];
    if let Some(home) = dirs::home_dir() {
        dirs.push(home.join("Applications"));
    }
    let mut out = vec![];
    for d in dirs {
        scan(&d, 0, &mut out);
    }
    out
}

/// 用系统默认方式打开(应用、文件、文件夹都行)
pub fn open(path: &str) -> Result<(), String> {
    Command::new("/usr/bin/open")
        .arg(path)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("打开 {path} 失败: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 这台 Mac 上真扫一遍:/System/Applications 里一定有「计算器」,图标也得能转出 PNG
    #[test]
    fn scan_and_icon_on_this_mac() {
        let apps = installed_apps();
        assert!(apps.len() > 10, "只扫到 {} 个应用", apps.len());
        let calc = apps.iter().find(|p| p.ends_with("Calculator.app")).expect("没扫到计算器");
        assert!(!app_name(calc).is_empty());
        let dir = std::env::temp_dir().join("xgtools-icon-test");
        let uri = app_icon(&calc.to_string_lossy(), &dir).expect("取图标失败");
        assert!(uri.starts_with("data:image/png;base64,"));
    }
}
