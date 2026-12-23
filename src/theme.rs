//! Aura theme: near-black ink under a color field taken from the current artwork,
//! white text at a few opacities, and an accent picked from the cover.

use eframe::egui::{Color32, FontFamily};

pub const INK: Color32 = Color32::from_rgb(9, 9, 11);
pub const MENU: Color32 = Color32::from_rgb(24, 24, 28);
pub const FALLBACK_ACCENT: Color32 = Color32::from_rgb(236, 226, 208);

pub const fn white(a: u8) -> Color32 {
    Color32::from_rgba_premultiplied(a, a, a, a)
}
pub const fn black(a: u8) -> Color32 {
    Color32::from_rgba_premultiplied(0, 0, 0, a)
}

pub const TEXT: Color32 = white(242);
pub const TEXT2: Color32 = white(165);
pub const MUTED: Color32 = white(110);
pub const HAIR: Color32 = white(22);
/// A playback mode that is on: shuffle, repeat
pub const ON: Color32 = Color32::from_rgb(52, 208, 118);
pub const SELECTED: Color32 = white(26);

pub const HEART_RED: Color32 = Color32::from_rgb(255, 59, 92);
/// YouTube mode: its mark, and how far a video has played
pub const VIDEO_RED: Color32 = Color32::from_rgb(255, 38, 56);
/// Links in a video's description, on plain black
pub const LINK_BLUE: Color32 = Color32::from_rgb(98, 170, 255);
/// The Favorites quick tile: a deep version of the heart red.
pub const FAVORITES_TILE: Color32 = Color32::from_rgb(120, 22, 48);

pub fn filled() -> FontFamily {
    FontFamily::Name("filled".into())
}
pub fn serif() -> FontFamily {
    FontFamily::Name("serif".into())
}
pub fn semibold() -> FontFamily {
    FontFamily::Name("semibold".into())
}

/// Fonts already on the system for scripts the bundled ones lack (Korean, Arabic, Thai...), so
/// a channel named in Hangul isn't a row of boxes. Read once; a new window reuses them.
pub fn system_fonts() -> &'static [(String, Vec<u8>, u32)] {
    static FONTS: std::sync::OnceLock<Vec<(String, Vec<u8>, u32)>> = std::sync::OnceLock::new();
    FONTS.get_or_init(|| {
        let mut files: Vec<String> = vec![];
        #[cfg(target_os = "linux")]
        for lang in ["ko", "ja", "zh-cn", "ar", "he", "hi", "th"] {
            // the regular weight of the first family that covers the language
            let out = std::process::Command::new("fc-list").args([&format!(":lang={lang}:style=Regular"), "file"]).output();
            let list = out.map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
            if let Some(file) = list.lines().filter_map(|l| l.split(':').next()).map(str::trim).find(|f| !f.is_empty()) {
                files.push(file.to_string());
            }
        }
        #[cfg(windows)]
        for name in ["malgun.ttf", "YuGothM.ttc", "msyh.ttc", "segoeui.ttf", "Nirmala.ttf", "Nirmala.ttc", "LeelawUI.ttf"] {
            files.push(format!(r"C:\Windows\Fonts\{name}"));
        }
        let mut seen = std::collections::HashSet::new();
        files.into_iter().filter(|f| seen.insert(f.clone())).filter_map(|f| Some((format!("system:{f}"), std::fs::read(&f).ok()?, 0))).collect()
    })
}
