//! 换掉 Windows 的鼠标指针，也能换回原来那套。
//!
//! 指针文件由前端画好传过来（src/lib/cursors/build.ts），存在应用数据目录的 cursors\<套名>\ 下。
//! 系统用哪些文件记在 HKCU\Control Panel\Cursors，改完调一次 SPI_SETCURSORS，马上生效，重启也还在。
//!
//! 换之前先把原来的每一项原样记进 cursors\original.json，还原就照着写回去。
//!
//! 只有 Windows 有：macOS 没有给软件换系统指针的正式办法，那边前端不显示这一页。

use serde::Deserialize;

#[derive(Deserialize)]
pub struct CursorFile {
    /// 注册表里的名字，比如 Arrow
    role: String,
    ext: String,
    b64: String,
}

#[cfg(windows)]
mod win {
    use super::CursorFile;
    use base64::Engine;
    use serde::{Deserialize, Serialize};
    use std::path::{Path, PathBuf};
    use std::ptr::null_mut;
    use tauri::Manager;
    use winapi::shared::minwindef::{DWORD, HKEY};
    use winapi::um::winnt::{KEY_READ, KEY_SET_VALUE, REG_DWORD, REG_EXPAND_SZ, REG_SZ};
    use winapi::um::winreg::{
        RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegQueryValueExW, RegSetValueExW, HKEY_CURRENT_USER,
    };

    const KEY: &str = r"Control Panel\Cursors";
    const SCHEMES: &str = r"Control Panel\Cursors\Schemes";
    /// 顺序是 Windows 方案那一行的顺序，和前端的 ROLES 一致
    const ROLES: [&str; 17] = [
        "Arrow", "Help", "AppStarting", "Wait", "Crosshair", "IBeam", "NWPen", "No", "SizeNS", "SizeWE",
        "SizeNWSE", "SizeNESW", "SizeAll", "UpArrow", "Hand", "Pin", "Person",
    ];
    /// 备份丢了时用：Windows 自带的那套
    const AERO: [&str; 17] = [
        "aero_arrow.cur", "aero_helpsel.cur", "aero_working.ani", "aero_busy.ani", "", "", "aero_pen.cur",
        "aero_unavail.cur", "aero_ns.cur", "aero_ew.cur", "aero_nwse.cur", "aero_nesw.cur", "aero_move.cur",
        "aero_up.cur", "aero_link.cur", "aero_pin.cur", "aero_person.cur",
    ];

    /// 一个注册表值，原样存：类型 + 字节。data 是 None 表示原来就没有这一项
    #[derive(Serialize, Deserialize, Clone)]
    struct Saved {
        name: String,
        kind: u32,
        data: Option<Vec<u8>>,
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }
    fn bytes(s: &str) -> Vec<u8> {
        wide(s).iter().flat_map(|c| c.to_le_bytes()).collect()
    }

    struct Key(HKEY);
    impl Key {
        fn open(path: &str) -> Result<Self, String> {
            let mut k: HKEY = null_mut();
            let r = unsafe {
                RegCreateKeyExW(
                    HKEY_CURRENT_USER, wide(path).as_ptr(), 0, null_mut(), 0, KEY_READ | KEY_SET_VALUE,
                    null_mut(), &mut k, null_mut(),
                )
            };
            if r == 0 { Ok(Key(k)) } else { Err(format!("打不开注册表（错误 {r}）")) }
        }
        fn get(&self, name: &str) -> Option<(u32, Vec<u8>)> {
            let n = wide(name);
            let (mut kind, mut len): (DWORD, DWORD) = (0, 0);
            unsafe {
                if RegQueryValueExW(self.0, n.as_ptr(), null_mut(), &mut kind, null_mut(), &mut len) != 0 {
                    return None;
                }
                let mut buf = vec![0u8; len as usize];
                if RegQueryValueExW(self.0, n.as_ptr(), null_mut(), &mut kind, buf.as_mut_ptr(), &mut len) != 0 {
                    return None;
                }
                buf.truncate(len as usize);
                Some((kind, buf))
            }
        }
        fn text(&self, name: &str) -> String {
            let raw = self.get(name).map(|v| v.1).unwrap_or_default();
            let w: Vec<u16> = raw.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            String::from_utf16_lossy(&w).trim_end_matches('\0').to_string()
        }
        fn set(&self, name: &str, kind: u32, data: &[u8]) -> Result<(), String> {
            let r = unsafe {
                RegSetValueExW(self.0, wide(name).as_ptr(), 0, kind, data.as_ptr(), data.len() as DWORD)
            };
            if r == 0 { Ok(()) } else { Err(format!("写注册表失败（错误 {r}）")) }
        }
        fn delete(&self, name: &str) {
            unsafe { RegDeleteValueW(self.0, wide(name).as_ptr()) };
        }
    }
    impl Drop for Key {
        fn drop(&mut self) {
            unsafe { RegCloseKey(self.0) };
        }
    }

    /// 让系统重新读一遍指针
    fn reload() -> Result<(), String> {
        use winapi::um::winuser::{SystemParametersInfoW, SPIF_SENDCHANGE, SPI_SETCURSORS};
        if unsafe { SystemParametersInfoW(SPI_SETCURSORS, 0, null_mut(), SPIF_SENDCHANGE) } == 0 {
            return Err("系统没有接受新的指针".into());
        }
        Ok(())
    }

    fn dir(app: &tauri::AppHandle) -> Result<PathBuf, String> {
        Ok(app.path().app_data_dir().map_err(|e| e.to_string())?.join("cursors"))
    }

    /// 现在用的是我们的哪一套；不是我们的就是 None
    fn current(key: &Key, dir: &Path) -> Option<String> {
        let p = PathBuf::from(key.text("Arrow"));
        let set = p.parent()?;
        (set.parent()? == dir).then(|| set.file_name().unwrap_or_default().to_string_lossy().into_owned())
    }

    pub fn status(app: &tauri::AppHandle) -> Result<Option<String>, String> {
        Ok(current(&Key::open(KEY)?, &dir(app)?))
    }

    fn put_back(key: &Key, saved: &[Saved]) -> Result<(), String> {
        for s in saved {
            match &s.data {
                Some(d) => key.set(&s.name, s.kind, d)?,
                None => key.delete(&s.name),
            }
        }
        Ok(())
    }

    fn snapshot(key: &Key) -> Vec<Saved> {
        ROLES.iter().copied().chain(["", "Scheme Source"]).map(|n| {
            let v = key.get(n);
            Saved { name: n.into(), kind: v.as_ref().map_or(REG_SZ, |v| v.0), data: v.map(|v| v.1) }
        }).collect()
    }

    pub fn apply(app: &tauri::AppHandle, set: &str, name: &str, files: Vec<CursorFile>) -> Result<(), String> {
        if !matches!(set, "white" | "black") || files.len() != ROLES.len() {
            return Err("指针文件不齐".into());
        }
        let root = dir(app)?;
        let home = root.join(set);
        std::fs::create_dir_all(&home).map_err(|e| e.to_string())?;
        let mut paths = vec![];
        for role in ROLES {
            let f = files.iter().find(|f| f.role == role).ok_or("指针文件不齐")?;
            if !matches!(f.ext.as_str(), "cur" | "ani") {
                return Err("指针文件不对".into());
            }
            let data = base64::engine::general_purpose::STANDARD.decode(&f.b64).map_err(|e| e.to_string())?;
            let p = home.join(format!("{role}.{}", f.ext));
            std::fs::write(&p, data).map_err(|e| e.to_string())?;
            paths.push(p.to_string_lossy().into_owned());
        }

        let key = Key::open(KEY)?;
        let before = snapshot(&key);
        // 已经是我们的就别再备份，不然原来那套就被盖掉了
        if current(&key, &root).is_none() {
            let json = serde_json::to_vec(&before).map_err(|e| e.to_string())?;
            std::fs::write(root.join("original.json"), json).map_err(|e| e.to_string())?;
        }
        let write = || -> Result<(), String> {
            for (role, p) in ROLES.iter().zip(&paths) {
                key.set(role, REG_SZ, &bytes(p))?;
            }
            // 登记成一个方案，Windows 自己的鼠标设置里也能看到这个名字
            Key::open(SCHEMES)?.set(name, REG_EXPAND_SZ, &bytes(&paths.join(",")))?;
            key.set("", REG_SZ, &bytes(name))?;
            key.set("Scheme Source", REG_DWORD, &1u32.to_le_bytes())?;
            reload()
        };
        // 写到一半失败就退回换之前的样子
        write().inspect_err(|_| {
            let _ = put_back(&key, &before);
            let _ = reload();
        })
    }

    pub fn restore(app: &tauri::AppHandle) -> Result<(), String> {
        let root = dir(app)?;
        let key = Key::open(KEY)?;
        if current(&key, &root).is_none() {
            return Ok(());
        }
        let saved: Option<Vec<Saved>> =
            std::fs::read(root.join("original.json")).ok().and_then(|b| serde_json::from_slice(&b).ok());
        match saved {
            Some(s) => put_back(&key, &s)?,
            None => {
                for (role, f) in ROLES.iter().zip(AERO) {
                    let v = if f.is_empty() { String::new() } else { format!(r"%SystemRoot%\cursors\{f}") };
                    key.set(role, REG_EXPAND_SZ, &bytes(&v))?;
                }
                key.set("", REG_SZ, &bytes(""))?;
                key.set("Scheme Source", REG_DWORD, &2u32.to_le_bytes())?;
            }
        }
        reload()
    }
}

/// 现在系统用的是我们的哪一套（white / black），不是我们的就是空
#[tauri::command]
pub fn cursor_status(app: tauri::AppHandle) -> Result<Option<String>, String> {
    #[cfg(windows)]
    return win::status(&app);
    #[cfg(not(windows))]
    {
        let _ = app;
        Ok(None)
    }
}

/// 换上一套。async：要写十几个文件，别卡住界面
#[tauri::command(async)]
pub fn cursor_apply(app: tauri::AppHandle, set: String, name: String, files: Vec<CursorFile>) -> Result<(), String> {
    #[cfg(windows)]
    return win::apply(&app, &set, &name, files);
    #[cfg(not(windows))]
    {
        let _ = (app, set, name, files.iter().map(|f| (&f.role, &f.ext, &f.b64)).count());
        Err("只有 Windows 能换系统指针".into())
    }
}

/// 换回原来那套
#[tauri::command(async)]
pub fn cursor_restore(app: tauri::AppHandle) -> Result<(), String> {
    #[cfg(windows)]
    return win::restore(&app);
    #[cfg(not(windows))]
    {
        let _ = app;
        Ok(())
    }
}
