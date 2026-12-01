//! 录系统声音 —— 非 Windows 版的空壳。
//!
//! Windows 走 WASAPI 回环（audio_loopback.rs）。macOS 没有对应的「回环」：
//! 系统声音只有 ScreenCaptureKit（macOS 13+）能抓，要单独接，这里先不做。
//! 录屏那边拿到 Handle 之前就会失败（见 record_commands::spawn_audio_pipe），
//! 自动退回「只录画面」。

pub const SAMPLE_RATE: u32 = 48_000;
pub const CHANNELS: u16 = 2;

pub struct Handle;

impl Handle {
    pub fn stop(&self) {}
}
