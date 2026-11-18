//! GitButler's default gray-ground light theme, from upstream commit
//! f8204d8162bfbf2f3733c0f450ed82310d52cd56 (2026-11-18).
//! UI roles: packages/but-ui/tokens/tokens.json.
//! Diff and syntax roles: crates/but-ui-gpui/src/theme.rs, Theme::gitbutler_on.

pub const BACKGROUND: u32 = 0xfcfcfc;
pub const CANVAS: u32 = 0xefefef;
pub const FOREGROUND: u32 = 0x1f1f1f;
pub const MUTED_FOREGROUND: u32 = 0x606060;
pub const BORDER: u32 = 0xcccccc;
pub const BORDER_SUBTLE: u32 = 0xd7d7d7;
pub const MUTED: u32 = 0xefefef;
pub const PRIMARY: u32 = 0x009090;
pub const PRIMARY_FOREGROUND: u32 = 0xffffff;
pub const PRIMARY_HOVER: u32 = 0x008686;
pub const PRIMARY_TEXT: u32 = 0x007979;
pub const SUCCESS: u32 = 0x00935f;
pub const SUCCESS_TEXT: u32 = 0x007c51;
pub const SUCCESS_MARK: u32 = 0x009c65;
pub const SUCCESS_ON_SOFT: u32 = 0x007444;
pub const DANGER: u32 = 0xe12e13;
pub const DANGER_TEXT: u32 = 0xca331c;
pub const DANGER_HOVER: u32 = 0xd62000;
pub const DANGER_MARK: u32 = 0xd64029;
pub const DANGER_ON_SOFT: u32 = 0xbe2207;
// Theme::readable_on's first 5% blend toward inverse-foreground reaching 4.5:1.
pub const SUCCESS_ON_SOLID: u32 = 0x329673;
pub const DANGER_ON_SOLID: u32 = 0xd76554;
pub const WARNING_MARK: u32 = 0xc67300;
pub const INFO: u32 = 0x2d7bfa;
pub const INFO_TEXT: u32 = 0x1f66d9;

// Alpha-bearing tokens are RRGGBBAA.
pub const HOVER: u32 = 0x1f1f1f0d;
pub const SELECTED_INACTIVE: u32 = 0x1f1f1f1a;
pub const SECONDARY: u32 = 0x1f1f1f14;
pub const INPUT: u32 = 0x1f1f1f42;
pub const RING: u32 = 0x1f1f1fb3;
pub const SCROLLBAR_THUMB: u32 = 0x1f1f1f26;
pub const SCROLLBAR_THUMB_HOVER: u32 = 0x1f1f1f40;

pub const DIFF_ADDED: u32 = 0x28a745;
pub const DIFF_REMOVED: u32 = 0xd73a49;
pub const DIFF_ADDED_BG: u32 = 0xeef7ee;
pub const DIFF_REMOVED_BG: u32 = 0xffeeed;
pub const DIFF_MUTED: u32 = 0x696c70;

pub const COMMENT: u32 = 0x6a737d;
pub const STRING: u32 = 0x032f62;
pub const CONSTANT: u32 = 0x005cc5;
pub const KEYWORD: u32 = 0xd73a49;
pub const FUNCTION: u32 = 0x6f42c1;
pub const TYPE: u32 = 0x6f42c1;
pub const TAG: u32 = 0x22863a;
