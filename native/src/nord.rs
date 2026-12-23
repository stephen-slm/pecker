//! Ghostty Nord, with the surface, contrast, and diff derivations used by
//! GitButler's native `Theme::painted` (crates/but-gpui/src/theme.rs).
//! GitButler loads this palette through crates/but-tty/src/ghostty.rs.

pub const BACKGROUND: u32 = 0x2e3440; // Pane and card interiors (`bg_1`).
pub const RECESSED: u32 = 0x232730; // Outer window canvas (`bg_2`).
pub const FOREGROUND: u32 = 0xd8dee9;
pub const MUTED: u32 = 0x9da3ae;
pub const COMMENT: u32 = 0x7b818c;
pub const BORDER: u32 = 0x616773;
pub const BORDER_SUBTLE: u32 = 0x4d535e;
pub const ACCENT: u32 = 0x88c0d0;
pub const ADDED: u32 = 0xa3be8c;
pub const REMOVED: u32 = 0xbf616a;
// Equal-lightness soft fills from GitButler's palette_colors at 69dbd9342ad0.
pub const ADDED_BG: u32 = 0x454e50;
pub const REMOVED_BG: u32 = 0x4f4753;
pub const ADDED_ON_SOFT: u32 = 0xaec49f;
pub const REMOVED_ON_SOFT: u32 = 0xcfb2bd;
pub const KEYWORD: u32 = 0xb692b0;
pub const FUNCTION: u32 = 0x81a1c1;
pub const TYPE: u32 = 0xebcb8b;
pub const TAG: u32 = 0xc88d96;
pub const SAFE_ON_SOLID: u32 = 0x57645b;
pub const DANGER_ON_SOLID: u32 = 0x6c5862;
