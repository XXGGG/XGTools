/*!
框选区域录屏。

# 怎么录的

用 ffmpeg 的 `gdigrab` 直接抓桌面上的一块矩形 —— 不用装任何东西，
ffmpeg 早就在包里了（格式转换那一页在用同一个）。

    -f gdigrab -offset_x X -offset_y Y -video_size WxH -i desktop

# 停止为什么不能 kill

格式转换那边取消是 `child.kill()` 然后把半截文件删掉 —— 那里本来就不要那个文件。
录屏正好相反：**那个文件就是成果**。硬杀 ffmpeg，MP4 的索引（moov）还没写进去，
出来的文件多数播放器直接打不开。

所以停止是往 ffmpeg 的标准输入写一个 `q` —— 它自己收尾、补索引、正常退出。
真正的「取消」（不要这段）才走 kill + 删文件。

# 一次只准录一段

录屏是「独占」的：屏幕就一块，同时跑两个 ffmpeg 抓同一块区域没有意义，
而且两个都在写 mp4，谁停谁不知道。所以状态是一个 `Option`，不是 map。
*/
use serde::Serialize;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Instant;
use tauri::{AppHandle, Emitter, Manager};
use tokio::io::AsyncWriteExt;

#[cfg(windows)]
#[allow(unused_imports)]
use std::os::windows::process::CommandExt;

// ─── 状态 ──────────────────────────────────────

/// 正在录的那一段
struct Recording {
    child: tokio::process::Child,
    output: PathBuf,
    started: Instant,
    /// 已经喊过停了。防止连点两次停止：第二次会等在一个已经退出的进程上
    stopping: bool,
    /// 抓声音那条线程。没开录声音时是 None
    audio: Option<crate::audio_loopback::Handle>,
}

#[derive(Default)]
pub struct RecordState {
    inner: Mutex<Option<Recording>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RecordStatus {
    pub recording: bool,
    /// 已经录了多少毫秒
    pub elapsed_ms: u64,
    /// 文件现在多大（字节）。ffmpeg 边写边涨，用来给个「还活着」的信号
    pub size_bytes: u64,
    pub output: Option<String>,
}

// ─── 工具 ──────────────────────────────────────

pub(crate) fn ffmpeg_path(app: &AppHandle) -> Result<PathBuf, String> {
    #[cfg(not(windows))]
    return crate::convert_commands::find_ff_bin(app, "ffmpeg")
        .ok_or_else(|| "没找到 ffmpeg。在终端里跑 brew install ffmpeg 装一个".into());
    #[allow(unreachable_code)]
    let dir = app
        .path()
        .resource_dir()
        .map_err(|e| format!("取资源目录失败: {e}"))?;
    let p = dir.join("resources/ffmpeg/ffmpeg.exe");
    if p.exists() {
        Ok(p)
    } else {
        Err("没找到 ffmpeg。去「格式转换」那一页点一下下载就有了".into())
    }
}

/// 录屏存哪。传空就存桌面（2026-10-12 用户要求，原来是「下载\Recordings」）；
/// 转出来的 GIF 跟录屏放同一个地方，所以也在桌面
fn resolve_dir(custom: Option<String>) -> Result<PathBuf, String> {
    let dir = match custom.as_deref().map(str::trim) {
        Some(s) if !s.is_empty() => PathBuf::from(s),
        _ => dirs::desktop_dir()
            .or_else(dirs::download_dir)
            .ok_or("找不到桌面目录")?,
    };
    std::fs::create_dir_all(&dir).map_err(|e| format!("建目录失败: {e}"))?;
    Ok(dir)
}

/// `名字 (1).mp4` 这种避重名，和格式转换那边一致
fn unique_path(path: PathBuf) -> PathBuf {
    if !path.exists() {
        return path;
    }
    let dir = path.parent().unwrap_or(std::path::Path::new(".")).to_path_buf();
    let stem = path.file_stem().unwrap_or_default().to_string_lossy().to_string();
    let ext = path.extension().unwrap_or_default().to_string_lossy().to_string();
    for i in 1..10000 {
        let c = dir.join(format!("{stem} ({i}).{ext}"));
        if !c.exists() {
            return c;
        }
    }
    path
}

// ─── 命令 ──────────────────────────────────────

/// 开始录。x/y/w/h 是**物理像素的屏幕绝对坐标**（前端已经乘过缩放）
#[tauri::command]
pub async fn start_recording(
    app: AppHandle,
    state: tauri::State<'_, RecordState>,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    fps: u32,
    dir: Option<String>,
    audio: Option<bool>,
    max_minutes: Option<u32>,
) -> Result<String, String> {
    if state.inner.lock().unwrap().is_some() {
        return Err("已经在录了".into());
    }

    /*
        宽高必须是偶数。

        libx264 用的是 4:2:0 色度采样（yuv420p），色度平面正好是亮度的一半，
        奇数边长除不尽 —— ffmpeg 直接报 "width not divisible by 2" 退出。
        手拖的选区十有八九是奇数，所以这里往下抹平，宁可少一像素。
    */
    let w = (width / 2) * 2;
    let h = (height / 2) * 2;
    if w < 16 || h < 16 {
        return Err("这块区域太小了，录不了".into());
    }

    let ff = ffmpeg_path(&app)?;
    let stamp = chrono_stamp();
    let out = unique_path(resolve_dir(dir)?.join(format!("record_{stamp}.mp4")));
    let out_str = out.to_string_lossy().to_string();

    let fps = fps.clamp(5, 60);
    let with_audio = audio.unwrap_or(false);

    /*
        声音走**命名管道**，不走 stdin。

        stdin 已经被「停止」占了 —— 停止是往它写一个 q 让 ffmpeg 自己收尾。
        两样东西挤一根管子没法收场，所以另开一条 `\\.\pipe\...`：
        Windows 上 ffmpeg 可以像读文件一样读命名管道。
    */
    let pipe_name = if with_audio {
        Some(format!("{PIPE_PREFIX}xgtools_rec_{}", std::process::id()))
    } else {
        None
    };

    #[cfg(windows)]
    let mut args: Vec<String> = vec![
        "-hide_banner".into(),
        "-loglevel".into(), "warning".into(),
        "-f".into(), "gdigrab".into(),
        // 另一路输入偶尔堵一下时，画面这边先攒着，别跟着丢帧
        "-thread_queue_size".into(), "1024".into(),
        "-framerate".into(), fps.to_string(),
        "-offset_x".into(), x.to_string(),
        "-offset_y".into(), y.to_string(),
        "-video_size".into(), format!("{w}x{h}"),
        "-draw_mouse".into(), "1".into(),
        "-i".into(), "desktop".into(),
    ];
    /*
        macOS 没有 gdigrab,抓屏是 avfoundation。它只能抓**整块屏**,
        不认「从哪儿开始抓多大」—— 所以先抓整屏,再用 crop 滤镜裁出选区。
        avfoundation 里屏幕排在摄像头后面,编号要现查(见 mac_screen_input)。
        第一次录会弹「屏幕录制」权限,没给的话录出来是黑的。
    */
    #[cfg(not(windows))]
    let (mut args, crop) = {
        let (screen, ox, oy) = mac_screen_input(&ff, x, y)?;
        let args: Vec<String> = vec![
            "-hide_banner".into(),
            "-loglevel".into(), "warning".into(),
            "-f".into(), "avfoundation".into(),
            "-thread_queue_size".into(), "1024".into(),
            "-framerate".into(), fps.to_string(),
            "-capture_cursor".into(), "1".into(),
            // 屏幕只给这几种格式,不指定的话 ffmpeg 每次先试 yuv420p 被拒再退回来,白打一屏警告
            "-pixel_format".into(), "uyvy422".into(),
            "-i".into(), format!("{screen}:none"),
        ];
        (args, format!("crop={w}:{h}:{}:{}", x - ox, y - oy))
    };
    if let Some(pipe) = &pipe_name {
        args.extend([
            "-f".into(), "f32le".into(),
            "-ar".into(), crate::audio_loopback::SAMPLE_RATE.to_string(),
            "-ac".into(), crate::audio_loopback::CHANNELS.to_string(),
            /*
                **别去探测这一路。**

                ffmpeg 打开输入时默认要先读一段样本猜格式（analyzeduration 默认 5 秒）。
                管道里的声音是**实时**流出来的，想读够 5 秒就得真等 5 秒 ——
                而这期间它顾不上读屏幕，gdigrab 已经抓下的那两三帧就一直定在那儿：
                录出来开头卡住好几秒（实测 3.8 秒），正是这么来的。

                采样率、声道数、位深上面全写死了，本来就没什么可猜的，关掉。
            */
            "-probesize".into(), "32".into(),
            "-analyzeduration".into(), "0".into(),
            "-thread_queue_size".into(), "1024".into(),
            "-i".into(), pipe.clone(),
        ]);
    }
    // avfoundation 报上来的帧率是个离谱的大数,不钉住输出帧率 x264 会按它算级别(实测 MB rate 超限警告)
    #[cfg(not(windows))]
    args.extend(["-vf".into(), crop, "-r".into(), fps.to_string()]);
    args.extend([
        "-c:v".into(), "libx264".into(),
        "-preset".into(), "veryfast".into(),
        "-crf".into(), "23".into(),
        "-pix_fmt".into(), "yuv420p".into(),
    ]);
    if with_audio {
        args.extend(["-c:a".into(), "aac".into(), "-b:a".into(), "160k".into()]);
    }
    args.extend([
        // 索引写在文件开头,拖进度条不用先读到尾
        "-movflags".into(), "+faststart".into(),
        "-y".into(),
        out_str.clone(),
    ]);

    /*
        管道要在 ffmpeg 起来**之前**建好。

        命名管道的规矩是先有服务端在听，客户端才连得上；反过来的话
        ffmpeg 打开那个路径直接报「找不到」，整条录制当场失败。
    */
    let audio = match &pipe_name {
        None => None,
        Some(pipe) => match spawn_audio_pipe(pipe) {
            Ok(h) => Some(h),
            Err(e) => {
                // 声音抓不起来不该连累画面：去掉声音那几个参数，照录不误
                eprintln!("[record] 声音没接上，这段只有画面: {e}");
                None
            }
        },
    };
    let args = if pipe_name.is_some() && audio.is_none() {
        strip_audio_args(args)
    } else {
        args
    };

    let mut cmd = tokio::process::Command::new(&ff);
    cmd.args(&args)
        // stdin 要留着 —— 停止就是往这儿写一个 q
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped());
    #[cfg(windows)]
    cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW

    let mut child = cmd.spawn().map_err(|e| format!("起 ffmpeg 失败: {e}"))?;

    /*
        **stderr 必须有人读。**

        接了管道却不读，管道缓冲区（几 KB）一满 ffmpeg 就卡在写日志上，
        画面和声音一起停，而外面看着像是「录了但没东西」。
        顺手把日志留下来 —— 出了问题能知道 ffmpeg 自己怎么说。
    */
    if let Some(err) = child.stderr.take() {
        tokio::spawn(async move {
            use tokio::io::{AsyncBufReadExt, BufReader};
            let mut lines = BufReader::new(err).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if !line.trim().is_empty() {
                    eprintln!("[ffmpeg] {line}");
                }
            }
        });
    }

    *state.inner.lock().unwrap() = Some(Recording {
        child,
        output: out.clone(),
        started: Instant::now(),
        stopping: false,
        audio,
    });

    /*
        到点自动停 —— 停的是「保存」，不是「作废」。

        真正要防的不是「录太久」，是**忘了在录**：点了开始去干别的，
        回来时硬盘已经被写掉十几个 G，而且全程没有任何提示。
        自动保存的话最坏也就是一段长录像被切成两截，一点东西都不丢。
    */
    if let Some(mins) = max_minutes.filter(|m| *m > 0) {
        let app2 = app.clone();
        let mine = out.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_secs(mins as u64 * 60)).await;
            // 这期间可能已经手动停了、甚至又开了新的一段，认准是不是同一个文件
            {
                let st = app2.state::<RecordState>();
                let g = st.inner.lock().unwrap();
                match g.as_ref() {
                    Some(r) if r.output == mine && !r.stopping => {}
                    _ => return,
                }
            }
            match finish(&app2).await {
                Ok(path) => {
                    let _ = app2.emit("record-auto-stopped", &path);
                }
                Err(e) => eprintln!("[record] 自动停止失败: {e}"),
            }
        });
    }

    let _ = app.emit("record-started", &out_str);
    Ok(out_str)
}

/// 停止并保存。返回文件路径
#[tauri::command]
pub async fn stop_recording(app: AppHandle) -> Result<String, String> {
    finish(&app).await
}

/// 真正的收尾。手动停止和到点自动停止走的是同一段
async fn finish(app: &AppHandle) -> Result<String, String> {
    let state = app.state::<RecordState>();
    // 先把整条记录取出来，别把锁带进 await —— MutexGuard 不能跨 await
    let mut rec = {
        let mut g = state.inner.lock().unwrap();
        match g.as_mut() {
            None => return Err("现在没在录".into()),
            Some(r) if r.stopping => return Err("正在收尾，等一下".into()),
            Some(r) => r.stopping = true,
        }
        g.take().unwrap()
    };

    let out = rec.output.clone();

    // 往 stdin 写 q：ffmpeg 收到就自己收尾（补 moov 索引）再退出
    if let Some(stdin) = rec.child.stdin.as_mut() {
        let _ = stdin.write_all(b"q\n").await;
        let _ = stdin.flush().await;
    }
    drop(rec.child.stdin.take()); // 关掉管道，ffmpeg 那边 read 才会返回

    /*
        声音放在 q 之后才收。

        反过来的话，ffmpeg 还在收尾而音轨已经断了，最后小半秒就成了哑片。
    */
    if let Some(a) = &rec.audio {
        a.stop();
    }

    /*
        给它 5 秒收尾。超时就硬杀 —— 文件多半废了，但总比界面一直卡着强。
        正常情况下几十毫秒就退了。
    */
    let waited = tokio::time::timeout(std::time::Duration::from_secs(5), rec.child.wait()).await;
    if waited.is_err() {
        let _ = rec.child.kill().await;
        let _ = rec.child.wait().await;
    }

    let out_str = out.to_string_lossy().to_string();
    if !out.exists() || std::fs::metadata(&out).map(|m| m.len()).unwrap_or(0) == 0 {
        let _ = std::fs::remove_file(&out);
        return Err("录出来是空的。多半是这块区域被别的窗口全挡住了".into());
    }

    let _ = app.emit("record-stopped", &out_str);
    Ok(out_str)
}

/// 不要这段。硬杀 + 删文件
#[tauri::command]
pub async fn cancel_recording(
    app: AppHandle,
    state: tauri::State<'_, RecordState>,
) -> Result<(), String> {
    let mut rec = match state.inner.lock().unwrap().take() {
        Some(r) => r,
        None => return Ok(()),
    };
    if let Some(a) = &rec.audio {
        a.stop();
    }
    let _ = rec.child.kill().await;
    let _ = rec.child.wait().await;
    let _ = std::fs::remove_file(&rec.output);
    let _ = app.emit("record-cancelled", ());
    Ok(())
}

#[tauri::command]
pub fn recording_status(state: tauri::State<'_, RecordState>) -> RecordStatus {
    let g = state.inner.lock().unwrap();
    match g.as_ref() {
        None => RecordStatus {
            recording: false,
            elapsed_ms: 0,
            size_bytes: 0,
            output: None,
        },
        Some(r) => RecordStatus {
            recording: true,
            elapsed_ms: r.started.elapsed().as_millis() as u64,
            size_bytes: std::fs::metadata(&r.output).map(|m| m.len()).unwrap_or(0),
            output: Some(r.output.to_string_lossy().to_string()),
        },
    }
}

/// 把录好的 mp4 转成 GIF。
///
/// 走两遍：先给这段视频算一张最合适的 256 色调色板，再拿这张板子转。
/// 一遍到底的话 GIF 只能用固定的网页安全色，渐变和肤色会花成一块一块。
#[tauri::command]
pub async fn recording_to_gif(
    app: AppHandle,
    input: String,
    fps: u32,
    width: u32,
) -> Result<String, String> {
    let ff = ffmpeg_path(&app)?;
    let src = PathBuf::from(&input);
    if !src.exists() {
        return Err("源文件不见了".into());
    }
    let out = unique_path(src.with_extension("gif"));
    let out_str = out.to_string_lossy().to_string();

    let fps = fps.clamp(5, 30);
    // width=0 表示不缩放；-1 让高按比例走，再对齐到偶数
    let scale = if width == 0 {
        "scale=trunc(iw/2)*2:-2:flags=lanczos".to_string()
    } else {
        format!("scale={}:-2:flags=lanczos", (width / 2) * 2)
    };
    let vf = format!("fps={fps},{scale},split[s0][s1];[s0]palettegen=stats_mode=diff[p];[s1][p]paletteuse=dither=bayer:bayer_scale=5");

    let mut cmd = tokio::process::Command::new(&ff);
    cmd.args([
        "-hide_banner", "-loglevel", "error",
        "-i", &input,
        "-vf", &vf,
        "-loop", "0",
        "-y", &out_str,
    ])
    .stdin(std::process::Stdio::null())
    .stdout(std::process::Stdio::null())
    .stderr(std::process::Stdio::piped());
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);

    let o = cmd.output().await.map_err(|e| format!("起 ffmpeg 失败: {e}"))?;
    if !o.status.success() {
        let msg = String::from_utf8_lossy(&o.stderr);
        return Err(format!("转 GIF 失败: {}", msg.lines().last().unwrap_or("").trim()));
    }
    Ok(out_str)
}

/// 这一段录像有没有声音轨
#[tauri::command]
pub async fn recording_has_audio(app: AppHandle, input: String) -> Result<bool, String> {
    let ff = ffmpeg_path(&app)?;
    let mut cmd = tokio::process::Command::new(&ff);
    // 没有 ffprobe 就拿 ffmpeg 顶：它把输入的流信息打在 stderr 上
    cmd.args(["-hide_banner", "-i", &input])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped());
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    let o = cmd.output().await.map_err(|e| format!("起 ffmpeg 失败: {e}"))?;
    let info = String::from_utf8_lossy(&o.stderr);
    Ok(info.contains("Audio:"))
}

/*
    这一段录像要不要留声音。**去掉之后还能加回来。**

    去掉：`-c copy -an` 重新封装一遍，不重编码，几百毫秒的事，画质一帧不动。
    原文件挪去 `<名字>.withaudio.mp4` 存着 —— 这就是「加回来」的依据。
    加回来：把存着的那份挪回原位。

    为什么不直接删原文件：用户按这颗按钮是在**试**，试完发现还是要声音是常事。
    多留一个文件的代价，比「删了找不回来」小得多。这份备份在结果条关掉时清掉
    （见 `drop_audio_backup`）。

    注意「加回来」只对**本来就录了声音**的那段有意义 —— 当初没录，
    这里再怎么弄也变不出声音来。所以前端只在这一段有音轨时才给按钮。
*/
fn audio_backup_of(path: &std::path::Path) -> PathBuf {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy().to_string();
    path.with_file_name(format!("{stem}.withaudio.mp4"))
}

#[tauri::command]
pub async fn set_recording_audio(
    app: AppHandle,
    input: String,
    keep: bool,
) -> Result<(), String> {
    let src = PathBuf::from(&input);
    if !src.exists() {
        return Err("文件不见了".into());
    }
    let backup = audio_backup_of(&src);

    if keep {
        // 加回来：把当初存着的那份挪回原位
        if !backup.exists() {
            return Err("没有留底，加不回来了".into());
        }
        std::fs::remove_file(&src).map_err(|e| format!("换回来失败: {e}"))?;
        std::fs::rename(&backup, &src).map_err(|e| format!("换回来失败: {e}"))?;
        return Ok(());
    }

    if backup.exists() {
        return Ok(()); // 已经是没声音的了
    }

    let ff = ffmpeg_path(&app)?;
    let tmp = src.with_file_name(format!(
        "{}.mute.tmp.mp4",
        src.file_stem().unwrap_or_default().to_string_lossy()
    ));
    let tmp_str = tmp.to_string_lossy().to_string();

    let mut cmd = tokio::process::Command::new(&ff);
    cmd.args([
        "-hide_banner", "-loglevel", "error",
        "-i", &input,
        // 只是重新封装：画面原样拷过去，声音那一路整个不要
        "-c", "copy", "-an",
        "-movflags", "+faststart",
        "-y", &tmp_str,
    ])
    .stdin(std::process::Stdio::null())
    .stdout(std::process::Stdio::null())
    .stderr(std::process::Stdio::piped());
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);

    let o = cmd.output().await.map_err(|e| format!("起 ffmpeg 失败: {e}"))?;
    if !o.status.success() {
        let _ = std::fs::remove_file(&tmp);
        let msg = String::from_utf8_lossy(&o.stderr);
        return Err(format!("去声音失败: {}", msg.lines().last().unwrap_or("").trim()));
    }

    // 先把原件挪去留底，再把新的顶上 —— 中间任何一步失败都还能找回来
    std::fs::rename(&src, &backup).map_err(|e| format!("留底失败: {e}"))?;
    if let Err(e) = std::fs::rename(&tmp, &src) {
        let _ = std::fs::rename(&backup, &src); // 顶不上就把原件放回去
        return Err(format!("换文件失败: {e}"));
    }
    Ok(())
}

/// 结果条关掉了：留底的那份没人要了
#[tauri::command]
pub fn drop_audio_backup(input: String) -> Result<(), String> {
    let backup = audio_backup_of(&PathBuf::from(&input));
    if backup.exists() {
        let _ = std::fs::remove_file(&backup);
    }
    Ok(())
}

/// 把声音那几个参数拆掉（抓不到声音时的退路）
/// 命名管道路径的前缀。认这一路输入靠它，别在两处各写一遍字面量。
const PIPE_PREFIX: &str = r"\\.\pipe\";

fn strip_audio_args(args: Vec<String>) -> Vec<String> {
    /*
        整块砍，不要按名字一个个挑。

        声音那一路输入是**连续的一段**：从 `-f f32le` 一直到 `-i` 那个管道，
        中间的 `-ar` `-ac` `-probesize` `-analyzeduration` `-thread_queue_size`
        都是给它的。按名字挑的话，以后往里加一个选项就得记得回来改这儿 ——
        漏一个就会留下一个没主的参数，ffmpeg 当场报错，整段录制失败。
        而且 `-thread_queue_size` 画面那一路也在用，按名字挑还会误伤。
    */
    let pipe_i = args.iter().position(|a| a.starts_with(PIPE_PREFIX));
    let block = pipe_i.and_then(|end| {
        let start = args[..end].iter().rposition(|a| a == "-f")?;
        Some((start, end)) // end 是管道路径本身，含在内
    });

    let mut out = Vec::with_capacity(args.len());
    let mut i = 0;
    while i < args.len() {
        if let Some((s, e)) = block {
            if i >= s && i <= e {
                i += 1;
                continue;
            }
        }
        let a = &args[i];
        if a == "-c:a" || a == "-b:a" {
            i += 2;
            continue;
        }
        out.push(a.clone());
        i += 1;
    }
    out
}

/// macOS:选区左上角 (x, y)(物理像素)落在哪块屏上 → (avfoundation 里那块屏的编号, 屏的物理左上角)
#[cfg(not(windows))]
fn mac_screen_input(ff: &std::path::Path, x: i32, y: i32) -> Result<(usize, i32, i32), String> {
    // 屏幕顺序:xcap 和 avfoundation 都按系统的显示器列表排,主屏在前
    let monitors = xcap::Monitor::all().map_err(|e| format!("列显示器失败: {e}"))?;
    let mut which = 0usize;
    let mut origin = (0, 0);
    for (i, m) in monitors.iter().enumerate() {
        let sf = m.scale_factor() as f64;
        let (mx, my) = ((m.x() as f64 * sf) as i32, (m.y() as f64 * sf) as i32);
        let (mw, mh) = ((m.width() as f64 * sf) as i32, (m.height() as f64 * sf) as i32);
        if x >= mx && x < mx + mw && y >= my && y < my + mh {
            which = i;
            origin = (mx, my);
            break;
        }
    }
    let out = std::process::Command::new(ff)
        .args(["-hide_banner", "-f", "avfoundation", "-list_devices", "true", "-i", ""])
        .output()
        .map_err(|e| format!("起 ffmpeg 失败: {e}"))?;
    let log = String::from_utf8_lossy(&out.stderr);
    // 形如 "[AVFoundation indev @ 0x..] [2] Capture screen 0"
    let mut screens: Vec<usize> = vec![];
    for line in log.lines() {
        if let Some(i) = line.find("] [") {
            let rest = &line[i + 3..];
            if let Some((idx, name)) = rest.split_once("] ") {
                if name.starts_with("Capture screen") {
                    if let Ok(n) = idx.parse() {
                        screens.push(n);
                    }
                }
            }
        }
    }
    let dev = *screens.get(which).or(screens.first()).ok_or("ffmpeg 没找到可以录的屏幕")?;
    Ok((dev, origin.0, origin.1))
}

/// 建命名管道、起抓声音的线程，再开一个任务把 PCM 往管道里写
#[cfg(not(windows))]
fn spawn_audio_pipe(_pipe: &str) -> Result<crate::audio_loopback::Handle, String> {
    Err("macOS 上暂不支持录系统声音".into())
}

#[cfg(windows)]
fn spawn_audio_pipe(pipe: &str) -> Result<crate::audio_loopback::Handle, String> {
    use tokio::io::AsyncWriteExt;
    use tokio::net::windows::named_pipe::ServerOptions;

    let server = ServerOptions::new()
        .first_pipe_instance(true)
        .create(pipe)
        .map_err(|e| format!("建管道失败: {e}"))?;

    /*
        **无界通道**：抓声音那条线程一秒都不能被堵住。

        原来是 64 格的有界通道（约 640ms）。ffmpeg 读管道读得慢一点，通道就满，
        抓声音的线程卡在 send 上不再去取 WASAPI 的包 —— 而设备那头的环形缓冲区
        转眼就被新数据盖掉，那几百毫秒的声音**永久丢了**，回过神来只能补静音。
        音轨里那些整段的数字零、以及接回来时的「啪」，就是这么来的。

        声音一秒才 384KB，backlog 再大也就几 MB，比丢声音划算得多。
    */
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Vec<u8>>();
    let handle = crate::audio_loopback::start(tx);

    tokio::spawn(async move {
        let mut server = server;
        // 等 ffmpeg 接上来
        if server.connect().await.is_err() {
            return;
        }
        while let Some(chunk) = rx.recv().await {
            if server.write_all(&chunk).await.is_err() {
                break; // ffmpeg 退了
            }
        }
        let _ = server.shutdown().await;
    });

    Ok(handle)
}

/// 在文件管理器里选中这个文件
#[tauri::command]
pub fn reveal_in_explorer(path: String) -> Result<(), String> {
    #[cfg(windows)]
    {
        let mut cmd = std::process::Command::new("explorer");
        cmd.args(["/select,", &path]);
        // explorer 是 GUI 程序，不加 CREATE_NO_WINDOW —— 加了新窗口会继承隐藏状态开不出来
        let _ = cmd.spawn().map_err(|e| format!("打开失败: {e}"))?;
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg("-R").arg(&path).spawn()
            .map_err(|e| format!("打开失败: {e}"))?;
    }
    Ok(())
}

/// 进程真正退出时把还在录的那段收掉，别留一个孤儿 ffmpeg 占着文件
pub fn shutdown(app: &AppHandle) {
    let state = app.state::<RecordState>();
    let mut g = state.inner.lock().unwrap();
    if let Some(mut rec) = g.take() {
        if let Some(a) = &rec.audio {
            a.stop();
        }
        let _ = rec.child.start_kill();
    }
}

/// 文件名里的时间戳。直接问系统要本地时间，不自己算时区
pub fn chrono_stamp() -> String {
    #[cfg(windows)]
    unsafe {
        let t = windows::Win32::System::SystemInformation::GetLocalTime();
        format!(
            "{}{:02}{:02}_{:02}{:02}{:02}",
            t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
        )
    }
    #[cfg(not(windows))]
    {
        // 本地时间交给系统的 date 命令算，和 Windows 那边一样不自己处理时区
        if let Ok(o) = std::process::Command::new("date").arg("+%Y%m%d_%H%M%S").output() {
            let s = String::from_utf8_lossy(&o.stdout).trim().to_string();
            if !s.is_empty() {
                return s;
            }
        }
        use std::time::{SystemTime, UNIX_EPOCH};
        format!(
            "{}",
            SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 管道没建起来时的退路：声音那一路的参数必须**整块**消失，
    /// 一个都不能剩 —— 剩下的会变成没主的参数，ffmpeg 当场报错。
    #[test]
    fn strip_audio_args_removes_whole_audio_input() {
        let args: Vec<String> = [
            "-f", "gdigrab",
            "-thread_queue_size", "1024",
            "-framerate", "30",
            "-i", "desktop",
            "-f", "f32le",
            "-ar", "48000",
            "-ac", "2",
            "-probesize", "32",
            "-analyzeduration", "0",
            "-thread_queue_size", "1024",
            "-i", concat!(r"\\.\pipe\", "xgtools_rec_1234"),
            "-c:v", "libx264",
            "-c:a", "aac",
            "-b:a", "160k",
            "-y", "out.mp4",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();

        let out = strip_audio_args(args);

        // 画面那一路原封不动，连它自己的 thread_queue_size 也要留着
        assert_eq!(
            out,
            vec![
                "-f", "gdigrab",
                "-thread_queue_size", "1024",
                "-framerate", "30",
                "-i", "desktop",
                "-c:v", "libx264",
                "-y", "out.mp4",
            ]
        );
        // 声音那一路的痕迹一点不剩
        for leftover in ["f32le", "-ar", "-ac", "-probesize", "-analyzeduration", "-c:a", "-b:a"] {
            assert!(!out.iter().any(|a| a == leftover), "还剩下 {leftover}");
        }
        assert!(!out.iter().any(|a| a.starts_with(PIPE_PREFIX)));
    }

    /// 本来就没开声音时，别乱动参数
    #[test]
    fn strip_audio_args_is_a_noop_without_audio() {
        let args: Vec<String> = ["-f", "gdigrab", "-i", "desktop", "-c:v", "libx264", "-y", "out.mp4"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(strip_audio_args(args.clone()), args);
    }
}
