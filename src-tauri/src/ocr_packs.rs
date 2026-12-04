//! 截图识字的「语言包」：中英文那套随安装包带着，别的文字体系（俄、日、韩、拉丁语系）按需下载。
//!
//! 每个语言包只是一个识字模型（rec）加一份字表。文字框的检测只做一次（中文那套的检测模型），
//! 然后每个装了的语言包把同一批框各自再认一遍，按文字特征挑结果 —— 多装几个包，截图也只多
//! 几次「认字」的时间，不会多跑几遍检测。
//!
//! 文件放在用户数据目录 ocr-packs/<id>/（rec.onnx + dict.txt），不进安装包、不进仓库。
//! 模型都是 PaddleOCR 官方的识字模型（Apache 2.0），从 Hugging Face 上的 ONNX 转换版下载，
//! 下完核对 sha256，对不上就不装。国内直连 Hugging Face 常常不通，失败了自动换 hf-mirror.com。

use paddle_ocr_rs::base_net::BaseNet;
use paddle_ocr_rs::crnn_net::CrnnNet;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::ocr_commands::OcrState;

/// 一个语言包。rule 决定「这一块要不要换成这个包认出来的结果」（见 accept）
pub struct Pack {
    pub id: &'static str,
    /// Hugging Face 上的仓库和路径（不含域名，主站和镜像共用）
    rec: &'static str,
    dict: &'static str,
    sha256: &'static str,
    pub size: u64,
}

pub const PACKS: &[Pack] = &[
    Pack {
        id: "ru",
        rec: "monkt/paddleocr-onnx/resolve/main/languages/eslav/rec.onnx",
        dict: "monkt/paddleocr-onnx/resolve/main/languages/eslav/dict.txt",
        sha256: "dc6bf0e855247decce214ba6dae5bc135fa0ad725a5918a7fcfb59fad6c9cdee",
        size: 7_870_092,
    },
    Pack {
        id: "ja",
        rec: "deepghs/paddleocr/resolve/main/rec/japan_PP-OCRv3_rec/model.onnx",
        dict: "deepghs/paddleocr/resolve/main/rec/japan_PP-OCRv3_rec/dict.txt",
        sha256: "37ab0d0c32a21c09d28682235da9dd6ce0af76699121203d2c5995cab5f12935",
        size: 10_085_330,
    },
    Pack {
        id: "ko",
        rec: "monkt/paddleocr-onnx/resolve/main/languages/korean/rec.onnx",
        dict: "monkt/paddleocr-onnx/resolve/main/languages/korean/dict.txt",
        sha256: "322f140154c820fcb83c3d24cfe42c9ec70dd1a1834163306a7338136e4f1eaa",
        size: 13_401_252,
    },
    Pack {
        id: "latin",
        rec: "monkt/paddleocr-onnx/resolve/main/languages/latin/rec.onnx",
        dict: "monkt/paddleocr-onnx/resolve/main/languages/latin/dict.txt",
        sha256: "614ffc2d6d3902d360fad7f1b0dd455ee45e877069d14c4e51a99dc4ef144409",
        size: 7_862_832,
    },
];

const HOSTS: [&str; 2] = ["https://huggingface.co", "https://hf-mirror.com"];

fn pack_dir(app: &AppHandle, id: &str) -> Result<PathBuf, String> {
    Ok(app.path().app_data_dir().map_err(|e| e.to_string())?.join("ocr-packs").join(id))
}

fn installed(app: &AppHandle, id: &str) -> bool {
    pack_dir(app, id).map(|d| d.join("rec.onnx").exists() && d.join("dict.txt").exists()).unwrap_or(false)
}

/// 读一个已装好的包，给识字用。坏了就返回错误，调用方跳过它
pub fn load(app: &AppHandle, id: &str) -> Result<CrnnNet, String> {
    let d = pack_dir(app, id)?;
    let mut net = CrnnNet::new();
    net.init_model_dict_file(
        &d.join("rec.onnx").to_string_lossy(),
        1,
        None,
        &d.join("dict.txt").to_string_lossy(),
    )
    .map_err(|e| e.to_string())?;
    Ok(net)
}

/// 所有装了的包，按 PACKS 的顺序
pub fn load_installed(app: &AppHandle) -> Vec<(&'static str, CrnnNet)> {
    PACKS
        .iter()
        .filter(|p| installed(app, p.id))
        .filter_map(|p| match load(app, p.id) {
            Ok(n) => Some((p.id, n)),
            Err(e) => {
                eprintln!("[OCR] pack {} failed, skip: {e}", p.id);
                None
            }
        })
        .collect()
}

// ─── 挑结果的规则 ─────────────────────────

fn in_range(c: char, lo: u32, hi: u32) -> bool {
    (lo..=hi).contains(&(c as u32))
}
pub fn has_cjk(s: &str) -> bool {
    s.chars().any(|c| in_range(c, 0x4E00, 0x9FFF))
}
fn has_cyrillic(s: &str) -> bool {
    s.chars().any(|c| in_range(c, 0x0400, 0x04FF))
}
/// 拉丁字母里没有的西里尔字母（д и я ж ……）。俄语包会把英文大写 HOME TOP BOX 认成
/// 长得一样的 НОМЕ ТОР ВОХ（实测），这种两边同形的字母不算数
fn has_distinct_cyrillic(s: &str) -> bool {
    const LOOKALIKE: &str = "АВЕКМНОРСТХаеорсхуѕіјӏ";
    s.chars().any(|c| in_range(c, 0x0400, 0x04FF) && !LOOKALIKE.contains(c))
}
fn has_kana(s: &str) -> bool {
    s.chars().any(|c| in_range(c, 0x3040, 0x30FF))
}
fn has_hangul(s: &str) -> bool {
    s.chars().any(|c| in_range(c, 0xAC00, 0xD7AF) || in_range(c, 0x1100, 0x11FF) || in_range(c, 0x3130, 0x318F))
}
/// 带变音符号的拉丁字母（é ü ñ ç ă ơ ……），英文里没有
fn has_latin_accent(s: &str) -> bool {
    s.chars().any(|c| in_range(c, 0x00C0, 0x024F) && c != '×' && c != '÷' || in_range(c, 0x1E00, 0x1EFF))
}

/// 这一块值不值得交给这个包再认一遍（中文那套已经认出来的样子 base）。
/// 只为省时间：每个包认一块大约几十毫秒，四个包把整张图每块都认一遍会多出一两秒
pub fn worth_trying(id: &str, base: &str) -> bool {
    match id {
        // 西里尔、拉丁：中文那套认出汉字的块肯定不是它们
        "ru" | "latin" => !has_cjk(base),
        // 日文、韩文：中文那套认出纯英文数字、而且没有怪符号的块，不用再认
        // 中文那套对谚文常常什么都认不出（空串、分数 NaN），这种一定要交给它们
        "ja" | "ko" => base.trim().is_empty() || !base.chars().all(|c| c.is_ascii_alphanumeric() || c.is_ascii_whitespace() || ".,:;!?'\"-_/()&%+#@".contains(c)),
        _ => true,
    }
}

/// 这一块要不要换成语言包认的结果。base = 中文那套认的，(text, score) = 这个包认的
pub fn accept(id: &str, base: &str, base_score: f32, text: &str, score: f32) -> bool {
    // 写成 !(>=) 而不是 <：分数可能是 NaN，NaN < 0.6 也是 false，会被放过去
    if !(score >= 0.6) {
        return false;
    }
    match id {
        // 西里尔：要有拉丁里没有的字母；只有同形字母时，得比中文那套更有把握才算
        "ru" => !has_cjk(base) && (has_distinct_cyrillic(text) || (has_cyrillic(text) && score > base_score + 0.05)),
        // 日文：认出了假名才算（纯汉字的块中文那套本来就认得好，不换）
        "ja" => has_kana(text) && score >= base_score - 0.1,
        // 韩文：中文那套根本认不出谚文，认出了就算
        "ko" => has_hangul(text),
        // 拉丁语系：认出了带变音符号的字母才算；纯英文中文那套就认得很好，不换
        "latin" => !has_cjk(base) && has_latin_accent(text) && score >= base_score - 0.05,
        _ => false,
    }
}

// ─── 下载 / 删除 / 列表 ─────────────────────────

#[derive(Serialize)]
pub struct PackInfo {
    id: &'static str,
    size: u64,
    installed: bool,
}

#[tauri::command]
pub fn ocr_packs_list(app: AppHandle) -> Vec<PackInfo> {
    PACKS.iter().map(|p| PackInfo { id: p.id, size: p.size, installed: installed(&app, p.id) }).collect()
}

#[derive(Serialize, Clone)]
struct PackProgress {
    id: String,
    loaded: u64,
    total: u64,
}

async fn fetch(app: &AppHandle, id: &str, path: &str, total_hint: u64) -> Result<Vec<u8>, String> {
    let mut last_err = String::new();
    for host in HOSTS {
        let url = format!("{host}/{path}");
        match fetch_one(app, id, &url, total_hint).await {
            Ok(b) => return Ok(b),
            Err(e) => last_err = format!("{host}: {e}"),
        }
    }
    Err(last_err)
}

async fn fetch_one(app: &AppHandle, id: &str, url: &str, total_hint: u64) -> Result<Vec<u8>, String> {
    let mut resp = reqwest::Client::new()
        .get(url)
        .timeout(std::time::Duration::from_secs(600))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status()));
    }
    let total = resp.content_length().unwrap_or(total_hint);
    let mut buf = Vec::with_capacity(total as usize);
    let mut last = 0u64;
    while let Some(chunk) = resp.chunk().await.map_err(|e| e.to_string())? {
        buf.extend_from_slice(&chunk);
        let n = buf.len() as u64;
        if n - last >= 256 * 1024 {
            last = n;
            let _ = app.emit("ocr-pack-progress", PackProgress { id: id.into(), loaded: n, total });
        }
    }
    Ok(buf)
}

/// 下载一个语言包，核对指纹，装好后马上让截图识字用上（不用重启）
#[tauri::command]
pub async fn ocr_pack_install(app: AppHandle, state: State<'_, OcrState>, id: String) -> Result<(), String> {
    let pack = PACKS.iter().find(|p| p.id == id).ok_or("没有这个语言包")?;
    let rec = fetch(&app, &id, pack.rec, pack.size).await?;
    let got = format!("{:x}", Sha256::digest(&rec));
    if got != pack.sha256 {
        return Err("下载的文件对不上（可能下坏了），没有安装，再试一次".into());
    }
    let dict_raw = fetch(&app, &id, pack.dict, 0).await?;
    let dict_raw = String::from_utf8(dict_raw).map_err(|_| "字表不是 UTF-8")?;
    // 字表加工成识字库要的样子：第一行 # 是 CTC 的空白位，最后一行是空格
    let chars: Vec<&str> = dict_raw.trim_end_matches(['\n', '\r']).split('\n').map(|l| l.trim_end_matches('\r')).collect();
    let dict = format!("#\n{}\n ", chars.join("\n"));

    let dir = pack_dir(&app, &id)?;
    tokio::fs::create_dir_all(&dir).await.map_err(|e| e.to_string())?;
    // 先写临时文件再改名，写到一半断了也不会留下一个「看着装好了」的坏包
    let tmp = dir.join("rec.onnx.part");
    tokio::fs::write(&tmp, &rec).await.map_err(|e| e.to_string())?;
    tokio::fs::write(dir.join("dict.txt"), dict).await.map_err(|e| e.to_string())?;
    tokio::fs::rename(&tmp, dir.join("rec.onnx")).await.map_err(|e| e.to_string())?;

    let net = load(&app, &id).map_err(|e| format!("装好了但读不出来：{e}"))?;
    let mut packs = state.packs.lock().map_err(|e| e.to_string())?;
    packs.retain(|(pid, _)| *pid != pack.id);
    packs.push((pack.id, net));
    Ok(())
}

#[tauri::command]
pub async fn ocr_pack_remove(app: AppHandle, state: State<'_, OcrState>, id: String) -> Result<(), String> {
    state.packs.lock().map_err(|e| e.to_string())?.retain(|(pid, _)| *pid != id);
    let dir = pack_dir(&app, &id)?;
    if dir.exists() {
        tokio::fs::remove_dir_all(&dir).await.map_err(|e| e.to_string())?;
    }
    Ok(())
}
