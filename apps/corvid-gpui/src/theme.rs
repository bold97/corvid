//! Colour tokens for the GPUI shell.
//!
//! The light palette is the default. Both palettes are deliberately low-contrast on surfaces and
//! high-contrast on text; accent colour is reserved for actions and unread state.

#[derive(Clone, Copy)]
pub struct Palette {
    pub canvas: u32,
    pub panel: u32,
    pub panel_alt: u32,
    pub sidebar: u32,
    pub border: u32,
    pub text: u32,
    pub muted: u32,
    pub faint: u32,
    pub accent: u32,
    pub accent_hover: u32,
    pub accent_soft: u32,
    pub accent_text: u32,
    pub selected: u32,
    pub hover: u32,
    pub danger: u32,
    pub danger_soft: u32,
    pub star: u32,
    pub online: u32,
}

impl Palette {
    pub const LIGHT: Self = Self {
        canvas: 0xeef2f7,
        panel: 0xffffff,
        panel_alt: 0xf7f9fc,
        sidebar: 0xf5f7fb,
        border: 0xe6eaf1,
        text: 0x1b2430,
        muted: 0x74809a,
        faint: 0xa2acbd,
        accent: 0x2f6bff,
        accent_hover: 0x1f57e0,
        accent_soft: 0xeaf1ff,
        accent_text: 0x1f57d6,
        selected: 0xeaf1ff,
        hover: 0xf4f7fc,
        danger: 0xd64545,
        danger_soft: 0xfdeeee,
        star: 0xf0a11a,
        online: 0x1f9d6a,
    };

    pub const DARK: Self = Self {
        canvas: 0x0f141b,
        panel: 0x161d27,
        panel_alt: 0x1a2230,
        sidebar: 0x121923,
        border: 0x253142,
        text: 0xe9eef6,
        muted: 0x97a3b6,
        faint: 0x66748a,
        accent: 0x5b8cff,
        accent_hover: 0x7aa1ff,
        accent_soft: 0x1c2a44,
        accent_text: 0x9db9ff,
        selected: 0x1b2940,
        hover: 0x1b2432,
        danger: 0xff7a7a,
        danger_soft: 0x3a1f26,
        star: 0xf4b942,
        online: 0x3ecf8e,
    };
}

pub const AVATARS: [(u32, u32); 6] = [
    (0xdbeafe, 0x2563eb),
    (0xfce7f3, 0xdb2777),
    (0xdcfce7, 0x15803d),
    (0xfef3c7, 0xb45309),
    (0xede9fe, 0x7c3aed),
    (0xcffafe, 0x0e7490),
];

pub fn avatar_colors(source: &str) -> (u32, u32) {
    let seed = source
        .bytes()
        .fold(0u32, |sum, byte| sum.wrapping_add(u32::from(byte)));
    AVATARS[seed as usize % AVATARS.len()]
}
