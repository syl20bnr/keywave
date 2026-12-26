//! The logos of the systems on the cards, as SVG.

/// Strength of the logo behind a name.
pub const WATERMARK: f32 = 0.15;

/// The logo behind a name. Only large, filled shapes still show when they are this faint.
pub fn watermark(os: Option<&str>) -> Option<&'static str> {
    match os {
        Some("linux") => Some(include_str!("../../desktop/icons/tux.svg")),
        os => logo(os),
    }
}

pub fn logo(os: Option<&str>) -> Option<&'static str> {
    Some(match os? {
        "windows" => include_str!("../../desktop/icons/windows.svg"),
        "macos" => include_str!("../../desktop/icons/macos.svg"),
        "linux" => include_str!("../../desktop/icons/linux.svg"),
        _ => return None,
    })
}
