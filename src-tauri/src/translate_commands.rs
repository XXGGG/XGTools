use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

// ─── 数据结构 ─────────────────────────────────────────

#[derive(Deserialize)]
pub struct TranslateRequest {
    pub text: String,
    pub source_lang: String, // "auto", "zh", "en", ...
    pub target_lang: String, // "zh", "en", ...
    pub engine: String,      // "google", "bing", "openai", "claude", "gemini", "deepseek"
    pub ai_config: Option<AiConfig>,
}

#[derive(Serialize, Clone)]
pub struct TranslateResult {
    pub text: String,
    pub detected_lang: Option<String>,
    pub engine: String,
}

#[derive(Deserialize, Clone)]
pub struct AiConfig {
    pub api_key: String,
    pub api_url: Option<String>,
    pub model: Option<String>,
    /// 本机模型要不要开思考（设置 → 大模型 里按功能开关；不传 = 关）
    #[serde(default)]
    pub think: Option<bool>,
}

// ─── Tauri Command ────────────────────────────────────

#[tauri::command]
pub async fn translate(request: TranslateRequest) -> Result<TranslateResult, String> {
    if request.text.trim().is_empty() {
        return Ok(TranslateResult {
            text: String::new(),
            detected_lang: None,
            engine: request.engine.clone(),
        });
    }

    // AI 引擎用的是用户自己的 key,失败通常是 key 或额度问题,换一家也救不了 —— 不降级,直接抛回去。
    if matches!(request.engine.as_str(),
        "openai" | "claude" | "gemini" | "deepseek"
        | "qwen" | "zhipu" | "yi" | "moonshot" | "groq" | "custom")
    {
        let config = request.ai_config.as_ref().ok_or("AI 引擎需要配置 API Key")?;
        return ai_translate(&request.text, &request.source_lang, &request.target_lang, config, &request.engine).await;
    }

    if !FREE_ENGINES.contains(&request.engine.as_str()) {
        return Err(format!("不支持的翻译引擎: {}", request.engine));
    }

    // 免费引擎全是"白嫖网页端接口",随时会被限流、改版或下架(Bing 那个 auth 端点就这么没的)。
    // 所以选中的失败时自动往后试,而不是把失败直接摔给用户。
    // 顺序:用户选的排第一,其余按 FREE_ENGINES 的顺序补齐。
    let mut chain: Vec<&str> = vec![request.engine.as_str()];
    chain.extend(FREE_ENGINES.iter().copied().filter(|e| *e != request.engine));

    let mut errors: Vec<String> = Vec::new();
    for engine in chain {
        match call_free_engine(engine, &request.text, &request.source_lang, &request.target_lang).await {
            Ok(r) => return Ok(r),
            Err(e) => errors.push(format!("{}: {}", engine, e)),
        }
    }
    Err(format!("所有免费引擎都失败了 —— {}", errors.join("；")))
}

/// 免费引擎清单,同时也是降级顺序。Google 放第一是因为实测最稳。
const FREE_ENGINES: &[&str] = &["google", "bing", "deepl", "mymemory"];

async fn call_free_engine(engine: &str, text: &str, src: &str, tgt: &str) -> Result<TranslateResult, String> {
    match engine {
        "google" => google_translate(text, src, tgt).await,
        "bing" => bing_translate(text, src, tgt).await,
        "deepl" => deepl_translate(text, src, tgt).await,
        "mymemory" => mymemory_translate(text, src, tgt).await,
        _ => Err(format!("不支持的翻译引擎: {}", engine)),
    }
}

// ─── Google Translate (免费) ──────────────────────────

async fn google_translate(text: &str, src: &str, tgt: &str) -> Result<TranslateResult, String> {
    let client = reqwest::Client::new();
    let resp = client
        .get("https://translate.googleapis.com/translate_a/single")
        .query(&[
            ("client", "gtx"),
            ("sl", src),
            ("tl", tgt),
            ("dt", "t"),
            ("q", text),
        ])
        .header("User-Agent", "Mozilla/5.0")
        .send()
        .await
        .map_err(|e| format!("Google 翻译请求失败: {}", e))?;

    let body: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| format!("Google 翻译解析失败: {}", e))?;

    // 拼接所有翻译片段: body[0] 是数组，每个元素 [0] 是翻译文本
    let mut translated = String::new();
    if let Some(segments) = body.get(0).and_then(|v| v.as_array()) {
        for seg in segments {
            if let Some(t) = seg.get(0).and_then(|v| v.as_str()) {
                translated.push_str(t);
            }
        }
    }

    if translated.is_empty() {
        return Err("Google 翻译返回空结果".into());
    }

    let detected = body.get(2).and_then(|v| v.as_str()).map(|s| s.to_string());

    Ok(TranslateResult {
        text: translated,
        detected_lang: detected,
        engine: "google".into(),
    })
}

// ─── Bing/Microsoft Translate (免费) ─────────────────
//
// 旧路子(edge.microsoft.com/translate/auth 换 token → api-edge.cognitive...)已经 404,
// 微软把那个端点撤了。现在走网页版:先抓 bing.com/translator 页面里的 IG 与
// params_AbusePreventionHelper = [key, token, ttl],再 form-post 到 ttranslatev3。
// 响应结构和旧端点一致,所以下面的解析没变。实测不需要 cookie。

/// 抓来的凭据。key 本身是毫秒时间戳,页面给的 ttl 是 3600000ms;
/// 这里按 50 分钟过期,留出余量,免得卡在边界上失败一次。
struct BingCreds {
    ig: String,
    key: String,
    token: String,
    fetched_at: std::time::Instant,
}
static BING_CREDS: std::sync::Mutex<Option<BingCreds>> = std::sync::Mutex::new(None);

const BING_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

async fn bing_fetch_creds(client: &reqwest::Client) -> Result<(String, String, String), String> {
    {
        let guard = BING_CREDS.lock().map_err(|_| "Bing 凭据锁中毒")?;
        if let Some(c) = guard.as_ref() {
            if c.fetched_at.elapsed() < std::time::Duration::from_secs(50 * 60) {
                return Ok((c.ig.clone(), c.key.clone(), c.token.clone()));
            }
        }
    }

    let html = client
        .get("https://www.bing.com/translator")
        .header("User-Agent", BING_UA)
        .send()
        .await
        .map_err(|e| format!("Bing 打开翻译页失败: {}", e))?
        .text()
        .await
        .map_err(|e| format!("Bing 翻译页读取失败: {}", e))?;

    // IG:"XXXXXXXX"
    let ig = html
        .split("IG:\"")
        .nth(1)
        .and_then(|s| s.split('"').next())
        .ok_or("Bing 页面里找不到 IG(页面结构可能又变了)")?
        .to_string();

    // params_AbusePreventionHelper = [1787629798358,"xxxx",3600000]
    let seg = html
        .split("params_AbusePreventionHelper")
        .nth(1)
        .and_then(|s| s.split(']').next())
        .ok_or("Bing 页面里找不到 AbusePreventionHelper(页面结构可能又变了)")?;
    let key = seg
        .split('[')
        .nth(1)
        .and_then(|s| s.split(',').next())
        .ok_or("Bing 凭据 key 解析失败")?
        .trim()
        .to_string();
    let token = seg
        .split('"')
        .nth(1)
        .ok_or("Bing 凭据 token 解析失败")?
        .to_string();

    if let Ok(mut guard) = BING_CREDS.lock() {
        *guard = Some(BingCreds {
            ig: ig.clone(),
            key: key.clone(),
            token: token.clone(),
            fetched_at: std::time::Instant::now(),
        });
    }
    Ok((ig, key, token))
}

async fn bing_translate(text: &str, src: &str, tgt: &str) -> Result<TranslateResult, String> {
    let client = reqwest::Client::new();
    let (ig, key, token) = bing_fetch_creds(&client).await?;

    let from = if src == "auto" { "auto-detect".to_string() } else { bing_lang_code(src).to_string() };
    let form = [
        ("fromLang", from.as_str()),
        ("text", text),
        ("to", bing_lang_code(tgt)),
        ("token", token.as_str()),
        ("key", key.as_str()),
    ];

    let resp = client
        .post(format!(
            "https://www.bing.com/ttranslatev3?isVertical=1&IG={}&IID=translator.5023",
            ig
        ))
        .header("User-Agent", BING_UA)
        .header("Referer", "https://www.bing.com/translator")
        .form(&form)
        .send()
        .await
        .map_err(|e| format!("Bing 翻译请求失败: {}", e))?;

    let result: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| format!("Bing 翻译解析失败: {}", e))?;

    // 凭据过期时 Bing 返回的是错误对象而不是数组,这时清掉缓存让下次重新抓
    let translated = match result
        .get(0)
        .and_then(|v| v.get("translations"))
        .and_then(|v| v.get(0))
        .and_then(|v| v.get("text"))
        .and_then(|v| v.as_str())
    {
        Some(t) => t.to_string(),
        None => {
            if let Ok(mut g) = BING_CREDS.lock() { *g = None; }
            return Err("Bing 翻译返回格式错误(凭据可能已过期,请重试)".into());
        }
    };

    let detected = result
        .get(0)
        .and_then(|v| v.get("detectedLanguage"))
        .and_then(|v| v.get("language"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());

    Ok(TranslateResult {
        text: translated,
        detected_lang: detected,
        engine: "bing".into(),
    })
}

/// Bing 语言代码映射
fn bing_lang_code(lang: &str) -> &str {
    match lang {
        "zh" => "zh-Hans",
        "en" => "en",
        "ja" => "ja",
        "ko" => "ko",
        "fr" => "fr",
        "de" => "de",
        "es" => "es",
        "ru" => "ru",
        _ => lang,
    }
}

// ─── DeepL 翻译 (免费 jsonrpc) ──────────────────────

/// DeepL 语言代码映射（大写）
fn deepl_lang_code(lang: &str) -> &str {
    match lang {
        "zh" => "ZH",
        "en" => "EN",
        "ja" => "JA",
        "ko" => "KO",
        "fr" => "FR",
        "de" => "DE",
        "es" => "ES",
        "ru" => "RU",
        "auto" => "auto",
        _ => lang,
    }
}

async fn deepl_translate(text: &str, src: &str, tgt: &str) -> Result<TranslateResult, String> {
    let client = reqwest::Client::new();

    // 1. 生成随机 id（参考 DeepLX: rand(100000..199999) * 1000）
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let id = ((nanos % 99999) as i64 + 100000) * 1000;

    // 2. 计算 timestamp（反检测：基于 'i' 字符数量调整）
    let ts_millis = (nanos / 1_000_000) as i64;
    let i_count = text.chars().filter(|c| *c == 'i').count() as i64;
    let ts = if i_count > 0 {
        let divisor = i_count + 1;
        ts_millis - (ts_millis % divisor) + divisor
    } else {
        ts_millis
    };

    // 3. 构建 source_lang
    let source_lang = if src == "auto" {
        "auto"
    } else {
        deepl_lang_code(src)
    };

    // 4. 构建请求体
    let body = serde_json::json!({
        "jsonrpc": "2.0",
        "method": "LMT_handle_texts",
        "id": id,
        "params": {
            "splitting": "newlines",
            "lang": {
                "source_lang_user_selected": source_lang,
                "target_lang": deepl_lang_code(tgt)
            },
            "texts": [{"text": text, "requestAlternatives": 3}],
            "timestamp": ts
        }
    });

    // 5. 反检测：修改 JSON 中 "method" 的空格风格
    let mut body_str = serde_json::to_string(&body)
        .map_err(|e| format!("DeepL 序列化失败: {}", e))?;
    if (id + 5) % 29 == 0 || (id + 3) % 13 == 0 {
        body_str = body_str.replacen("\"method\":\"", "\"method\" : \"", 1);
    } else {
        body_str = body_str.replacen("\"method\":\"", "\"method\": \"", 1);
    }

    // 6. 发送请求（模拟浏览器 headers）
    let resp = client
        .post("https://www2.deepl.com/jsonrpc")
        .header("Content-Type", "application/json")
        .header("Accept", "*/*")
        .header("Accept-Language", "en-US,en;q=0.9")
        .header("Origin", "https://www.deepl.com")
        .header("Referer", "https://www.deepl.com/")
        .header("Sec-Fetch-Dest", "empty")
        .header("Sec-Fetch-Mode", "cors")
        .header("Sec-Fetch-Site", "same-site")
        .header("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/134.0.0.0 Safari/537.36")
        .body(body_str)
        .send()
        .await
        .map_err(|e| format!("DeepL 请求失败: {}", e))?;

    let status = resp.status();
    let result: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| format!("DeepL 解析失败: {}", e))?;

    if !status.is_success() {
        let err_msg = result
            .get("error")
            .and_then(|e| e.get("message"))
            .and_then(|m| m.as_str())
            .unwrap_or("未知错误");
        return Err(format!("DeepL API 错误 ({}): {}", status, err_msg));
    }

    // 7. 解析: result.result.texts[0].text
    let translated = result
        .get("result")
        .and_then(|r| r.get("texts"))
        .and_then(|t| t.get(0))
        .and_then(|t| t.get("text"))
        .and_then(|t| t.as_str())
        .ok_or("DeepL 返回格式错误")?
        .to_string();

    /*
        DeepL 网页接口被判成「旧版客户端」时不报错,而是 200 + 把一句英文提示当译文塞回来
        (2026-11-12 实测:"You're using an older version of DeepL…")。
        照单全收的话用户看到的「译文」就是这句话,降级链也不会往下走 —— 当失败处理
    */
    if translated.contains("older version of DeepL") || translated.contains("update to the latest version") {
        return Err("DeepL 网页接口要求升级客户端，这次用不了".into());
    }

    let detected = result
        .get("result")
        .and_then(|r| r.get("lang"))
        .and_then(|l| l.as_str())
        .map(|s| s.to_lowercase());

    Ok(TranslateResult {
        text: translated,
        detected_lang: detected,
        engine: "deepl".into(),
    })
}



// ─── MyMemory 翻译 (免费，中国可用) ────────────────

/// MyMemory 语言代码映射
fn mymemory_lang_code(lang: &str) -> &str {
    match lang {
        "zh" => "zh-CN",
        "en" => "en-GB",
        _ => lang,
    }
}

async fn mymemory_translate(text: &str, src: &str, tgt: &str) -> Result<TranslateResult, String> {
    let client = reqwest::Client::new();

    // MyMemory 不支持 auto，但如果 src 是 auto 就用 "autodetect"
    let from = if src == "auto" { "autodetect" } else { mymemory_lang_code(src) };
    let to = mymemory_lang_code(tgt);
    let langpair = format!("{}|{}", from, to);

    let resp = client
        .get("https://api.mymemory.translated.net/get")
        .query(&[("q", text), ("langpair", &langpair)])
        .header("User-Agent", "Mozilla/5.0")
        .send()
        .await
        .map_err(|e| format!("MyMemory 请求失败: {}", e))?;

    let status = resp.status();
    let result: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| format!("MyMemory 解析失败: {}", e))?;

    if !status.is_success() {
        return Err(format!("MyMemory API 错误 ({}): {:?}", status, result));
    }

    // 解析: responseData.translatedText
    let translated = result
        .get("responseData")
        .and_then(|r| r.get("translatedText"))
        .and_then(|t| t.as_str())
        .ok_or("MyMemory 返回格式错误")?
        .to_string();

    if translated.is_empty() {
        return Err("MyMemory 返回空结果".into());
    }

    // 尝试从 matches 中获取检测语言
    let detected = result
        .get("matches")
        .and_then(|m| m.get(0))
        .and_then(|m| m.get("source"))
        .and_then(|s| s.as_str())
        .map(|s| s.split('-').next().unwrap_or(s).to_string());

    Ok(TranslateResult {
        text: translated,
        detected_lang: detected,
        engine: "mymemory".into(),
    })
}

// ─── AI 翻译引擎 ─────────────────────────────────────

const TRANSLATE_SYSTEM_PROMPT: &str = r#"You are a professional translation engine. Your sole purpose is to translate text accurately.

Rules:
- Only output the translated text, nothing else
- Do not explain, do not add notes, do not answer questions
- If the input is Chinese, translate to English
- If the input is English, translate to Chinese
- Preserve formatting, line breaks, and punctuation style
- For technical terms, keep commonly used English terms as-is
- Markers like ⟦0⟧ ⟦1⟧ ⟦2⟧ mark separate items: copy every marker exactly, keep them in order, and translate only the text after each one"#;

async fn ai_translate(
    text: &str,
    src: &str,
    tgt: &str,
    config: &AiConfig,
    engine: &str,
) -> Result<TranslateResult, String> {
    if config.api_key.is_empty() {
        return Err(format!("{} 需要配置 API Key", engine));
    }

    // 腾讯 Hy-MT 系列是专门的翻译模型：不吃系统提示，要用它训练时那句固定的话
    // 「将以下文本翻译为 X，只输出译文」，目标语言要写全名。用户在「大模型」里给翻译选了它，就走这条
    if is_hymt(config) {
        let target = if tgt.starts_with("zh") { "中文" } else { "英语" };
        let prompt = format!("将以下文本翻译为{target}，注意只需要输出翻译后的结果，不要额外解释：\n\n{text}");
        let out = openai_compatible_request("", &prompt, config, engine).await?;
        return Ok(TranslateResult { text: out.trim().to_string(), detected_lang: None, engine: engine.into() });
    }

    let lang_hint = build_lang_hint(src, tgt);
    let user_msg = if lang_hint.is_empty() {
        text.to_string()
    } else {
        format!("{}\n\n{}", lang_hint, text)
    };

    let translated = match engine {
        "claude" => claude_request(TRANSLATE_SYSTEM_PROMPT, &user_msg, config).await?,
        "gemini" => gemini_request(TRANSLATE_SYSTEM_PROMPT, &user_msg, config).await?,
        _ => openai_compatible_request(TRANSLATE_SYSTEM_PROMPT, &user_msg, config, engine).await?,
    };

    Ok(TranslateResult {
        text: translated.trim().to_string(),
        detected_lang: None,
        engine: engine.into(),
    })
}

/// 模型名里带 hy-mt（比如 Ollama 里的 hf.co/tencent/Hy-MT3-7B-GGUF:Q4_K_M）就是腾讯的翻译专用模型
fn is_hymt(config: &AiConfig) -> bool {
    config.model.as_deref().map(|m| m.to_lowercase().contains("hy-mt")).unwrap_or(false)
}

/// 替前端问本机 Ollama（列模型、看模型能力、聊天）。
///
/// 不能在网页里直接 fetch：正式版的页面地址是 http://tauri.localhost，Ollama 默认只认
/// localhost / 127.0.0.1 这些来源，直接回 403 —— 开发版（http://127.0.0.1:5173）不受影响，
/// 所以开发时一切正常，装上正式版就「连不上本机 Ollama」（2026-12-04 用户截图）。
/// 从 Rust 发请求不带来源头，没有这个问题。返回 (状态码, 回包 JSON)。
#[tauri::command]
pub async fn ollama_call(
    url: String,
    path: String,
    body: Option<serde_json::Value>,
) -> Result<(u16, serde_json::Value), String> {
    let full = format!("{}{}", url.trim_end_matches('/'), path);
    let client = reqwest::Client::new();
    let req = match body {
        Some(b) => client.post(&full).json(&b),
        None => client.get(&full),
    };
    let resp = req
        .timeout(std::time::Duration::from_secs(300))
        .send()
        .await
        .map_err(|e| format!("连不上本机 Ollama: {e}"))?;
    let status = resp.status().as_u16();
    let text = resp.text().await.map_err(|e| e.to_string())?;
    let json = serde_json::from_str(&text).unwrap_or(serde_json::Value::String(text));
    Ok((status, json))
}

/// 显卡显存（MB）：返回空闲最多的那张卡的 (已用, 总量)。
///
/// 翻译走本机模型前先看一眼：显存被 ComfyUI 这类占满时，再让 Ollama 把模型塞进去，
/// 要么挤爆、要么退到内存里慢得没法用（12-23 用户要的）。
/// 靠 nvidia-smi 查；没有 N 卡 / 没装驱动就返回空，前端当「不知道」处理，不拦。
#[tauri::command]
pub async fn gpu_vram() -> Option<(u64, u64)> {
    let mut cmd = tokio::process::Command::new("nvidia-smi");
    cmd.args(["--query-gpu=memory.used,memory.total", "--format=csv,noheader,nounits"])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    let out = tokio::time::timeout(std::time::Duration::from_secs(3), cmd.output()).await.ok()?.ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| {
            let mut it = l.split(',').map(|x| x.trim().parse::<u64>().ok());
            Some((it.next()??, it.next()??))
        })
        .max_by_key(|(used, total)| total.saturating_sub(*used))
}

// ─── 译文手改后,让原文跟着改 ─────────────────────────

const SYNC_EDIT_SYSTEM_PROMPT: &str = r#"You keep a source text and its translation consistent.
The user has edited the translation by hand. Update the SOURCE text so that it matches the edited translation.

Rules:
- Remove or change ONLY the parts of the source that correspond to what the user removed or changed in the translation
- If the user added something to the translation, add the matching words to the source in the right place
- Keep everything else in the source character-for-character identical: wording, punctuation, spacing, line breaks
- Clean up only the separators left behind by a removal (for example a doubled comma or space)
- The translation is often loose: it may reorder, merge or drop parts of the source. Match by MEANING, not by position. If the user deleted a word like "Chinese-style" (中式), delete the source word that expresses it ("chinese") even if the sentence structure differs
- If a deleted translation word has no counterpart anywhere in the source, return the source unchanged
- Output ONLY the updated source text. No quotes, no explanation, no markers

Example
SOURCE: a girl wearing a chinese dress with a side slit, long hair, smiling
ORIGINAL TRANSLATION: 一位身穿侧开衩中式连衣裙、长发、面带微笑的女孩
EDITED TRANSLATION: 一位身穿侧开衩连衣裙、长发、面带微笑的女孩
Updated SOURCE: a girl wearing a dress with a side slit, long hair, smiling"#;

/// 译文被用户手改之后,让 AI 把原文里对应的部分一起改掉。
///
/// 这件事只有 AI 引擎做得到:要知道「中国」对着原文里的哪个词,得有词与词的对应关系,
/// Google / 离线包只给整句。所以只收 AI 引擎,别的直接报错让前端提示。
#[tauri::command]
pub async fn sync_source_edit(
    engine: String,
    ai_config: AiConfig,
    source: String,
    translation: String,
    edited: String,
) -> Result<String, String> {
    if ai_config.api_key.is_empty() {
        return Err(format!("{} 需要配置 API Key", engine));
    }
    let user_msg = format!(
        "SOURCE:\n<<<\n{source}\n>>>\n\nORIGINAL TRANSLATION:\n<<<\n{translation}\n>>>\n\nEDITED TRANSLATION:\n<<<\n{edited}\n>>>\n\nUpdated SOURCE:"
    );
    let out = match engine.as_str() {
        "claude" => claude_request(SYNC_EDIT_SYSTEM_PROMPT, &user_msg, &ai_config).await?,
        "gemini" => gemini_request(SYNC_EDIT_SYSTEM_PROMPT, &user_msg, &ai_config).await?,
        "openai" | "deepseek" | "qwen" | "zhipu" | "yi" | "moonshot" | "groq" | "custom" => {
            openai_compatible_request(SYNC_EDIT_SYSTEM_PROMPT, &user_msg, &ai_config, &engine).await?
        }
        _ => return Err(format!("{} 不是 AI 引擎,没法联动修改原文", engine)),
    };
    // 模型偶尔会把我们的 <<< >>> 分隔符原样带出来,剥掉
    let out = out.trim();
    let out = out.strip_prefix("<<<").unwrap_or(out);
    let out = out.strip_suffix(">>>").unwrap_or(out);
    Ok(out.trim().to_string())
}

/// 通用的「给一段系统提示 + 一段用户输入,拿回模型的回答」。
/// 提示词页的 Anima 打磨用它 —— 系统提示放在前端(lib/prompt/anima.ts),改提示词不用动 Rust。
/// 走的是翻译设置里配好的 AI 引擎(同一份 Key / 地址 / 模型)。
#[tauri::command]
pub async fn ai_complete(
    engine: String,
    ai_config: AiConfig,
    system: String,
    user: String,
) -> Result<String, String> {
    if ai_config.api_key.is_empty() {
        return Err(format!("{} 需要配置 API Key", engine));
    }
    let out = match engine.as_str() {
        "claude" => claude_request(&system, &user, &ai_config).await?,
        "gemini" => gemini_request(&system, &user, &ai_config).await?,
        "openai" | "deepseek" | "qwen" | "zhipu" | "yi" | "moonshot" | "groq" | "custom" => {
            openai_compatible_request(&system, &user, &ai_config, &engine).await?
        }
        _ => return Err(format!("{} 不是 AI 引擎", engine)),
    };
    Ok(strip_think(&out))
}

fn build_lang_hint(src: &str, tgt: &str) -> String {
    let src_name = lang_display_name(src);
    let tgt_name = lang_display_name(tgt);
    if src == "auto" {
        format!("Translate to {}:", tgt_name)
    } else {
        format!("Translate from {} to {}:", src_name, tgt_name)
    }
}

fn lang_display_name(code: &str) -> &str {
    match code {
        "zh" => "Chinese",
        "en" => "English",
        "ja" => "Japanese",
        "ko" => "Korean",
        "fr" => "French",
        "de" => "German",
        "es" => "Spanish",
        "ru" => "Russian",
        "auto" => "Auto-detect",
        _ => code,
    }
}

/// OpenAI-compatible API (OpenAI, DeepSeek, 通义千问, 智谱, 零一万物, Moonshot, Groq, 自定义)
async fn openai_compatible_request(
    system: &str,
    user_msg: &str,
    config: &AiConfig,
    engine: &str,
) -> Result<String, String> {
    let (default_url, default_model) = match engine {
        "openai" => ("https://api.openai.com/v1/chat/completions", "gpt-4o-mini"),
        "deepseek" => ("https://api.deepseek.com/chat/completions", "deepseek-chat"),
        "qwen" => ("https://dashscope.aliyuncs.com/compatible-mode/v1/chat/completions", "qwen-plus"),
        "zhipu" => ("https://open.bigmodel.cn/api/paas/v4/chat/completions", "glm-4-flash"),
        "yi" => ("https://api.lingyiwanwu.com/v1/chat/completions", "yi-lightning"),
        "moonshot" => ("https://api.moonshot.cn/v1/chat/completions", "moonshot-v1-8k"),
        "groq" => ("https://api.groq.com/openai/v1/chat/completions", "llama-3.1-8b-instant"),
        _ => ("https://api.openai.com/v1/chat/completions", "gpt-4o-mini"),
    };

    // 用户填的往往是 https://xxx/v1 这种根地址(Ollama、各种中转站都这么写),
    // 没带 /chat/completions 就补上;带了就原样用
    let url_owned = config
        .api_url
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .map(|u| {
            let u = u.trim_end_matches('/');
            if u.ends_with("/chat/completions") { u.to_string() } else { format!("{u}/chat/completions") }
        })
        .unwrap_or_else(|| default_url.to_string());
    let url = url_owned.as_str();
    let model = config.model.as_deref().unwrap_or(default_model);

    // 系统提示为空就只发用户那一条（Hy-MT 这类翻译模型不吃系统提示）
    let messages = if system.is_empty() {
        serde_json::json!([{ "role": "user", "content": user_msg }])
    } else {
        serde_json::json!([
            { "role": "system", "content": system },
            { "role": "user", "content": user_msg }
        ])
    };
    let mut body = serde_json::json!({
        "model": model,
        "messages": messages,
        "temperature": 0.1
    });
    // 本机模型服务(Ollama / LM Studio 这类填 127.0.0.1 的)跑的多半是带"思考"的模型,
    // 翻译一句先想十秒纯属浪费,还会把想法混进译文。Ollama 的 OpenAI 兼容接口认
    // reasoning_effort:"none" 关掉;只对本机地址加 —— 云端厂商对陌生字段有的直接报错。
    if is_hymt(config) {
        // 模型卡给的推荐采样；它不是思考模型，不发 reasoning_effort（发了 Ollama 会报不支持）
        body["temperature"] = serde_json::json!(0.7);
        body["top_p"] = serde_json::json!(0.6);
    } else if url.contains("127.0.0.1") || url.contains("localhost") {
        if config.think != Some(true) {
            body["reasoning_effort"] = serde_json::json!("none");
        }
        // 本机小模型温度给 0：翻译、拆标签都要每次一样的结果(qwen3.5 不传时默认是 1，忽好忽坏)
        body["temperature"] = serde_json::json!(0);
    }

    let client = reqwest::Client::new();
    let resp = client
        .post(url)
        .header("Authorization", format!("Bearer {}", config.api_key))
        .header("Content-Type", "application/json")
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("{} 请求失败: {}", engine, e))?;

    let status = resp.status();
    let result: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| format!("{} 解析失败: {}", engine, e))?;

    if !status.is_success() {
        let err_msg = result
            .get("error")
            .and_then(|e| e.get("message"))
            .and_then(|m| m.as_str())
            .unwrap_or("未知错误");
        return Err(format!("{} API 错误: {}", engine, err_msg));
    }

    result
        .get("choices")
        .and_then(|c| c.get(0))
        .and_then(|c| c.get("message"))
        .and_then(|m| m.get("content"))
        .and_then(|c| c.as_str())
        .map(strip_think)
        .ok_or(format!("{} 返回格式错误", engine))
}

/// 把模型吐出来的 <think>…</think> 整段去掉。关了思考的模型有时还会留一对空标签,
/// 没关的会把整段推理塞进译文前面 —— 两种都不该出现在翻译结果里。
fn strip_think(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(start) = rest.find("<think>") {
        out.push_str(&rest[..start]);
        match rest[start..].find("</think>") {
            Some(end) => rest = &rest[start + end + "</think>".len()..],
            None => { rest = ""; break }
        }
    }
    out.push_str(rest);
    out.trim().to_string()
}

/// Claude API (Anthropic Messages API)
async fn claude_request(system: &str, user_msg: &str, config: &AiConfig) -> Result<String, String> {
    let url = config
        .api_url
        .as_deref()
        .unwrap_or("https://api.anthropic.com/v1/messages");
    let model = config
        .model
        .as_deref()
        .unwrap_or("claude-sonnet-4-20250514");

    let body = serde_json::json!({
        "model": model,
        "max_tokens": 4096,
        "system": system,
        "messages": [
            { "role": "user", "content": user_msg }
        ]
    });

    let client = reqwest::Client::new();
    let resp = client
        .post(url)
        .header("x-api-key", &config.api_key)
        .header("anthropic-version", "2023-06-01")
        .header("Content-Type", "application/json")
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("Claude 请求失败: {}", e))?;

    let status = resp.status();
    let result: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| format!("Claude 解析失败: {}", e))?;

    if !status.is_success() {
        let err_msg = result
            .get("error")
            .and_then(|e| e.get("message"))
            .and_then(|m| m.as_str())
            .unwrap_or("未知错误");
        return Err(format!("Claude API 错误: {}", err_msg));
    }

    result
        .get("content")
        .and_then(|c| c.get(0))
        .and_then(|c| c.get("text"))
        .and_then(|t| t.as_str())
        .map(|s| s.to_string())
        .ok_or("Claude 返回格式错误".into())
}

/// Gemini API (Google Generative AI)
async fn gemini_request(system: &str, user_msg: &str, config: &AiConfig) -> Result<String, String> {
    let model = config
        .model
        .as_deref()
        .unwrap_or("gemini-2.0-flash");

    let url = if let Some(custom_url) = &config.api_url {
        format!("{}?key={}", custom_url, config.api_key)
    } else {
        format!(
            "https://generativelanguage.googleapis.com/v1beta/models/{}:generateContent?key={}",
            model, config.api_key
        )
    };

    let body = serde_json::json!({
        "system_instruction": {
            "parts": [{ "text": system }]
        },
        "contents": [{
            "parts": [{ "text": user_msg }]
        }],
        "generationConfig": {
            "temperature": 0.1
        }
    });

    let client = reqwest::Client::new();
    let resp = client
        .post(&url)
        .header("Content-Type", "application/json")
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("Gemini 请求失败: {}", e))?;

    let status = resp.status();
    let result: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| format!("Gemini 解析失败: {}", e))?;

    if !status.is_success() {
        let err_msg = result
            .get("error")
            .and_then(|e| e.get("message"))
            .and_then(|m| m.as_str())
            .unwrap_or("未知错误");
        return Err(format!("Gemini API 错误: {}", err_msg));
    }

    result
        .get("candidates")
        .and_then(|c| c.get(0))
        .and_then(|c| c.get("content"))
        .and_then(|c| c.get("parts"))
        .and_then(|p| p.get(0))
        .and_then(|p| p.get("text"))
        .and_then(|t| t.as_str())
        .map(|s| s.to_string())
        .ok_or("Gemini 返回格式错误".into())
}

// ─── 获取模型列表 ────────────────────────────────────

#[derive(Deserialize)]
pub struct ListModelsRequest {
    pub engine: String,
    pub api_key: String,
    pub api_url: Option<String>,
}

#[tauri::command]
pub async fn list_models(request: ListModelsRequest) -> Result<Vec<String>, String> {
    if request.api_key.is_empty() {
        return Err("需要 API Key".into());
    }

    let client = reqwest::Client::new();

    match request.engine.as_str() {
        "claude" => list_claude_models(&client, &request).await,
        "gemini" => list_gemini_models(&client, &request).await,
        _ => list_openai_compatible_models(&client, &request).await,
    }
}

/// OpenAI 兼容的 /models 接口
async fn list_openai_compatible_models(
    client: &reqwest::Client,
    req: &ListModelsRequest,
) -> Result<Vec<String>, String> {
    // 从 chat/completions URL 推导 models URL
    let default_base = match req.engine.as_str() {
        "openai" => "https://api.openai.com/v1",
        "deepseek" => "https://api.deepseek.com",
        "qwen" => "https://dashscope.aliyuncs.com/compatible-mode/v1",
        "zhipu" => "https://open.bigmodel.cn/api/paas/v4",
        "yi" => "https://api.lingyiwanwu.com/v1",
        "moonshot" => "https://api.moonshot.cn/v1",
        "groq" => "https://api.groq.com/openai/v1",
        _ => "",
    };

    let base_url = if let Some(custom) = &req.api_url {
        // 用户自定义 URL，去掉 /chat/completions 部分
        custom
            .trim_end_matches('/')
            .trim_end_matches("/chat/completions")
            .to_string()
    } else {
        default_base.to_string()
    };

    if base_url.is_empty() {
        return Err("无法确定 API 基础 URL".into());
    }

    let url = format!("{}/models", base_url);

    let resp = client
        .get(&url)
        .header("Authorization", format!("Bearer {}", req.api_key))
        .send()
        .await
        .map_err(|e| format!("获取模型列表失败: {}", e))?;

    if !resp.status().is_success() {
        return Err(format!("获取模型列表失败 ({})", resp.status()));
    }

    let result: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| format!("解析模型列表失败: {}", e))?;

    // OpenAI 格式: { "data": [{ "id": "gpt-4o-mini", ... }] }
    let models = result
        .get("data")
        .and_then(|d| d.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|m| m.get("id").and_then(|id| id.as_str()))
                .map(|s| s.to_string())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    Ok(models)
}

/// Claude /v1/models
async fn list_claude_models(
    client: &reqwest::Client,
    req: &ListModelsRequest,
) -> Result<Vec<String>, String> {
    let url = req
        .api_url
        .as_deref()
        .map(|u| {
            u.trim_end_matches('/')
                .trim_end_matches("/messages")
                .to_string()
                + "/models"
        })
        .unwrap_or_else(|| "https://api.anthropic.com/v1/models".to_string());

    let resp = client
        .get(&url)
        .header("x-api-key", &req.api_key)
        .header("anthropic-version", "2023-06-01")
        .send()
        .await
        .map_err(|e| format!("获取 Claude 模型列表失败: {}", e))?;

    if !resp.status().is_success() {
        return Err(format!("获取 Claude 模型列表失败 ({})", resp.status()));
    }

    let result: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| format!("解析 Claude 模型列表失败: {}", e))?;

    // Claude 格式: { "data": [{ "id": "claude-...", ... }] }
    let models = result
        .get("data")
        .and_then(|d| d.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|m| m.get("id").and_then(|id| id.as_str()))
                .map(|s| s.to_string())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    Ok(models)
}

/// Gemini models
async fn list_gemini_models(
    client: &reqwest::Client,
    req: &ListModelsRequest,
) -> Result<Vec<String>, String> {
    let url = format!(
        "https://generativelanguage.googleapis.com/v1beta/models?key={}",
        req.api_key
    );

    let resp = client
        .get(&url)
        .send()
        .await
        .map_err(|e| format!("获取 Gemini 模型列表失败: {}", e))?;

    if !resp.status().is_success() {
        return Err(format!("获取 Gemini 模型列表失败 ({})", resp.status()));
    }

    let result: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| format!("解析 Gemini 模型列表失败: {}", e))?;

    // Gemini 格式: { "models": [{ "name": "models/gemini-2.0-flash", ... }] }
    let models = result
        .get("models")
        .and_then(|d| d.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|m| {
                    m.get("name")
                        .and_then(|n| n.as_str())
                        .map(|s| s.trim_start_matches("models/").to_string())
                })
                // 只保留支持 generateContent 的模型
                .filter(|name| name.starts_with("gemini"))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    Ok(models)
}

// ─── 下载到应用数据目录 ──────────────────────────────

#[derive(Clone, serde::Serialize)]
pub struct DownloadProgress {
    pub url: String,
    pub loaded: u64,
    pub total: u64,
}

/// 把一个 URL 下到 $APPDATA/<rel_path>,边下边发 download-progress 事件。
///
/// 离线翻译的模型放在 Mozilla 的 CDN 上,那边不给 CORS 头,网页里 fetch 直接
/// "Failed to fetch";走 Rust 的 reqwest 没这回事。先写 .part,下完再改名,
/// 中途断了不会留半个文件冒充下完了。
#[tauri::command]
pub async fn download_to_appdata(app: tauri::AppHandle, url: String, rel_path: String) -> Result<(), String> {
    use tauri::{Emitter, Manager};
    use tokio::io::AsyncWriteExt;

    let dest = app.path().app_data_dir().map_err(|e| e.to_string())?.join(&rel_path);
    if let Some(parent) = dest.parent() {
        tokio::fs::create_dir_all(parent).await.map_err(|e| e.to_string())?;
    }
    let tmp = dest.with_extension("part");

    let mut resp = reqwest::get(&url).await.map_err(|e| format!("请求失败: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status()));
    }
    let total = resp.content_length().unwrap_or(0);
    let mut file = tokio::fs::File::create(&tmp).await.map_err(|e| e.to_string())?;
    let mut loaded = 0u64;
    let mut last_emit = 0u64;
    while let Some(chunk) = resp.chunk().await.map_err(|e| format!("下载中断: {e}"))? {
        file.write_all(&chunk).await.map_err(|e| e.to_string())?;
        loaded += chunk.len() as u64;
        // 每 512KB 报一次就够画进度条了,按 chunk 报会有几千个事件
        if loaded - last_emit >= 512 * 1024 {
            last_emit = loaded;
            let _ = app.emit("download-progress", DownloadProgress { url: url.clone(), loaded, total });
        }
    }
    file.flush().await.map_err(|e| e.to_string())?;
    drop(file);
    tokio::fs::rename(&tmp, &dest).await.map_err(|e| e.to_string())?;
    let _ = app.emit("download-progress", DownloadProgress { url, loaded, total });
    Ok(())
}
