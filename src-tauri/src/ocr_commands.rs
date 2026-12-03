use paddle_ocr_rs::ocr_lite::OcrLite;
use paddle_ocr_rs::ocr_result::TextBlock;
use serde::Serialize;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{AppHandle, Manager, State};

#[derive(Serialize)]
pub struct OcrResult {
    pub text_blocks: Vec<TextBlock>,
    pub scale_factor: f32,
}

pub struct OcrState {
    pub ocr: Mutex<Option<OcrLite>>,
    /// 认俄语（西里尔字母）的第二套识字模型（PP-OCRv5 eslav，俄 / 乌 / 白俄 / 保加利亚 + 英文）。
    /// 中文那套只认中英文，看到 Вход 这种字认不出来，截图翻译也就拿不到字（2026-12-04 用户问）。
    /// 文件不在（比如新克隆的仓库没拷这两个文件）就是 None，截图翻译照旧只认中英文
    pub ocr_ru: Mutex<Option<OcrLite>>,
    pub initializing: AtomicBool,
}

const RU_REC: &str = "eslav_PP-OCRv5_mobile_rec_infer.onnx";
/// 字表：第一行 # 是 CTC 的空白位、最后一行是空格，中间 517 个字。模型里没带字表，只能另给文件
const RU_DICT: &str = "eslav_dict.txt";

/// 一段文字里有没有西里尔字母
fn has_cyrillic(s: &str) -> bool {
    s.chars().any(|c| ('\u{0400}'..='\u{04FF}').contains(&c))
}

/// 有没有拉丁字母里没有的西里尔字母（д и я ж ……）。
/// 只靠「有西里尔字母」不行：俄语那套会把英文大写 HOME TOP BOX 认成长得一样的 НОМЕ ТОР ВОХ，
/// 这种字形两边都有的字母不算数
fn has_distinct_cyrillic(s: &str) -> bool {
    const LOOKALIKE: &str = "АВЕКМНОРСТХаеорсхуѕіјӏ";
    s.chars().any(|c| ('\u{0400}'..='\u{04FF}').contains(&c) && !LOOKALIKE.contains(c))
}

/// 一段文字里有没有汉字
fn has_cjk(s: &str) -> bool {
    s.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c))
}

/// 初始化 OCR 模型（首次调用时加载，之后跳过）
#[tauri::command]
pub async fn ocr_init(
    app: AppHandle,
    state: State<'_, OcrState>,
) -> Result<(), String> {
    // 已初始化？
    {
        let guard = state.ocr.lock().map_err(|e| e.to_string())?;
        if guard.is_some() {
            eprintln!("[OCR] Already initialized, skipping");
            return Ok(());
        }
    }

    // 正在初始化？（防止并发重入）
    if state.initializing.swap(true, Ordering::SeqCst) {
        eprintln!("[OCR] Already initializing, waiting...");
        loop {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            let guard = state.ocr.lock().map_err(|e| e.to_string())?;
            if guard.is_some() {
                return Ok(());
            }
        }
    }

    let resource_dir = app.path().resource_dir()
        .map_err(|e| format!("Failed to get resource dir: {}", e))?;
    let ocr_dir = resource_dir.join("resources").join("ocr");

    let ocr_dir = if ocr_dir.exists() {
        ocr_dir
    } else {
        let dev_dir = std::env::current_dir()
            .unwrap_or_default()
            .join("resources")
            .join("ocr");
        if dev_dir.exists() {
            dev_dir
        } else {
            state.initializing.store(false, Ordering::SeqCst);
            return Err(format!("OCR model directory not found. Tried:\n  {}\n  {}",
                ocr_dir.display(), dev_dir.display()));
        }
    };

    eprintln!("[OCR] Loading models from: {}", ocr_dir.display());

    let det_path = ocr_dir.join("ch_PP-OCRv4_det_infer.onnx");
    let cls_path = ocr_dir.join("ch_ppocr_mobile_v2.0_cls_infer.onnx");
    let rec_path = ocr_dir.join("ch_PP-OCRv4_rec_infer.onnx");

    let det_data = std::fs::read(&det_path)
        .map_err(|e| { state.initializing.store(false, Ordering::SeqCst); format!("Failed to read det: {}", e) })?;
    let cls_data = std::fs::read(&cls_path)
        .map_err(|e| { state.initializing.store(false, Ordering::SeqCst); format!("Failed to read cls: {}", e) })?;
    let rec_data = std::fs::read(&rec_path)
        .map_err(|e| { state.initializing.store(false, Ordering::SeqCst); format!("Failed to read rec: {}", e) })?;

    eprintln!("[OCR] Model files read OK");

    let ocr_result = tokio::task::spawn_blocking(move || {
        eprintln!("[OCR] Initializing ONNX sessions (single thread)...");
        let mut ocr = OcrLite::new();
        ocr.init_models_from_memory(
            &det_data,
            &cls_data,
            &rec_data,
            1,
        )
        .map_err(|e| format!("Failed to init OCR models: {}", e))?;
        eprintln!("[OCR] ONNX sessions ready");
        Ok::<OcrLite, String>(ocr)
    })
    .await
    .map_err(|e| { state.initializing.store(false, Ordering::SeqCst); format!("Task join error: {}", e) })?;

    // 俄语那套：检测、方向两个模型和中文共用，只换识字模型。缺文件就跳过，不算失败
    let ru_rec = ocr_dir.join(RU_REC);
    let ru_dict = ocr_dir.join(RU_DICT);
    if ru_rec.exists() && ru_dict.exists() {
        let paths = (det_path.clone(), cls_path.clone(), ru_rec, ru_dict);
        let ru = tokio::task::spawn_blocking(move || {
            let mut o = OcrLite::new();
            o.init_models_with_dict(
                &paths.0.to_string_lossy(),
                &paths.1.to_string_lossy(),
                &paths.2.to_string_lossy(),
                &paths.3.to_string_lossy(),
                1,
            )
            .map(|_| o)
            .map_err(|e| e.to_string())
        })
        .await;
        match ru {
            Ok(Ok(o)) => {
                *state.ocr_ru.lock().map_err(|e| e.to_string())? = Some(o);
                eprintln!("[OCR] Cyrillic model ready");
            }
            Ok(Err(e)) => eprintln!("[OCR] Cyrillic model failed, skip: {e}"),
            Err(e) => eprintln!("[OCR] Cyrillic model task failed, skip: {e}"),
        }
    }

    match ocr_result {
        Ok(ocr) => {
            let mut guard = state.ocr.lock().map_err(|e| e.to_string())?;
            *guard = Some(ocr);
            eprintln!("[OCR] Init complete!");
            Ok(())
        }
        Err(e) => {
            state.initializing.store(false, Ordering::SeqCst);
            Err(e)
        }
    }
}

/// OCR 检测：接收 PNG 图片的 raw binary body
/// 参数通过 headers 传递：x-scale-factor
#[tauri::command]
pub async fn ocr_detect(
    state: State<'_, OcrState>,
    request: tauri::ipc::Request<'_>,
) -> Result<OcrResult, String> {
    // 从 raw body 获取 PNG 数据
    let png_data = match request.body() {
        tauri::ipc::InvokeBody::Raw(data) => data.clone(),
        _ => return Err("Expected raw binary data (PNG)".to_string()),
    };

    // 从 header 获取 scale_factor
    let scale_factor: f32 = request.headers()
        .get("x-scale-factor")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse().ok())
        .unwrap_or(1.0);

    eprintln!("[OCR] ocr_detect: png_data={} bytes, sf={}", png_data.len(), scale_factor);

    // 从 state 取出 OcrLite
    let mut ocr = {
        let mut guard = state.ocr.lock().map_err(|e| e.to_string())?;
        guard.take().ok_or("OCR not initialized")?
    };
    let mut ocr_ru = state.ocr_ru.lock().map_err(|e| e.to_string())?.take();

    let (ocr_back, ru_back, detect_result) = tokio::task::spawn_blocking(move || {
        // 解码 PNG → DynamicImage
        let image = match image::load(
            std::io::Cursor::new(&png_data),
            image::ImageFormat::Png,
        ) {
            Ok(img) => img,
            Err(e) => return (ocr, ocr_ru, Err(format!("Failed to decode PNG: {}", e))),
        };

        let rgb_image = image.to_rgb8();
        let (width, height) = rgb_image.dimensions();
        let max_size = width.max(height);

        eprintln!("[OCR] Running detection on {}x{} ...", width, height);

        let ocr_result = ocr.detect_angle_rollback(
            &rgb_image,
            50,
            max_size,
            0.5,
            0.3,
            1.6,
            false,
            false,
            0.9,
        );

        match ocr_result {
            Ok(mut result) => {
                eprintln!("[OCR] Found {} text blocks", result.text_blocks.len());
                /*
                  有不含汉字的块，就用俄语那套再认一遍（纯中文截图不多花时间）。
                  不能按「把握低」来挑：中文那套把 Вход 认成 BxOA 还有 0.94 的把握，西里尔字母在它眼里
                  就是长得像的拉丁字母。两套的检测模型和参数完全一样，切出来的框一一对应；
                  某个框俄语那套认出了西里尔字母、自己也有把握，就换成俄语的结果。
                  俄语那套也认英文，英文截图它认出来还是拉丁字母，不会被换。
                */
                let doubtful = result.text_blocks.iter().any(|b| !has_cjk(&b.text));
                if let (true, Some(ru)) = (doubtful, ocr_ru.as_mut()) {
                    if let Ok(r) = ru.detect_angle_rollback(&rgb_image, 50, max_size, 0.5, 0.3, 1.6, false, false, 0.9) {
                        if r.text_blocks.len() == result.text_blocks.len() {
                            for (b, rb) in result.text_blocks.iter_mut().zip(r.text_blocks) {
                                let distinct = has_distinct_cyrillic(&rb.text) && rb.text_score >= 0.6;
                                let surer = has_cyrillic(&rb.text) && rb.text_score > b.text_score + 0.05;
                                if !has_cjk(&b.text) && (distinct || surer) {
                                    b.text = rb.text;
                                    b.text_score = rb.text_score;
                                }
                            }
                        }
                    }
                }
                (ocr, ocr_ru, Ok(OcrResult {
                    text_blocks: result.text_blocks,
                    scale_factor,
                }))
            },
            Err(e) => {
                eprintln!("[OCR] Detection failed: {}", e);
                (ocr, ocr_ru, Err(format!("OCR detection failed: {}", e)))
            },
        }
    })
    .await
    .map_err(|e| format!("Task join error: {}", e))?;

    // 放回 OcrLite
    {
        let mut guard = state.ocr.lock().map_err(|e| e.to_string())?;
        *guard = Some(ocr_back);
    }
    *state.ocr_ru.lock().map_err(|e| e.to_string())? = ru_back;

    detect_result
}

/// 释放 OCR 资源
#[tauri::command]
pub fn ocr_release(state: State<'_, OcrState>) -> Result<(), String> {
    let mut guard = state.ocr.lock().map_err(|e| e.to_string())?;
    *guard = None;
    *state.ocr_ru.lock().map_err(|e| e.to_string())? = None;
    Ok(())
}
