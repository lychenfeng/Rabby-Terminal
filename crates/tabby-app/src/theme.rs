//! Application-wide UI color palette derived from the appearance theme setting.

use gpui_kit::{rgb, App, Global, Rgba};

/// Semantic UI colors for a theme.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    pub is_light: bool,
    /// Main window/content background.
    pub background: Rgba,
    /// Panels, cards, inputs and sidebars.
    pub surface: Rgba,
    /// Slightly darker/alternate input and disabled surface.
    pub surface_alt: Rgba,
    /// Headers, tab bar, dropdowns and dialog surfaces.
    pub panel: Rgba,
    /// Inactive tab fill.
    pub tab_inactive: Rgba,
    /// Secondary button fill.
    pub button: Rgba,
    /// Standard borders and dividers.
    pub border: Rgba,
    /// Stronger borders (dialogs, focused fields).
    pub border_strong: Rgba,
    /// Hover fill.
    pub hover: Rgba,
    /// Selected row fill.
    pub selection: Rgba,
    /// Primary accent (buttons, focus rings, active markers).
    pub accent: Rgba,
    /// Accent hover fill.
    pub accent_hover: Rgba,
    /// Text/icon color rendered on top of `accent`.
    pub on_accent: Rgba,
    /// Informational accent text (links, secondary actions).
    pub accent_text: Rgba,
    /// Primary body text.
    pub text: Rgba,
    /// Strong text (titles, input values, active tab).
    pub text_strong: Rgba,
    /// Slightly softer body text.
    pub text_secondary: Rgba,
    /// Muted/hint text.
    pub text_muted: Rgba,
    /// Very dim helper text.
    pub text_dim: Rgba,
    /// Inactive tab label.
    pub text_inactive_tab: Rgba,
    /// Error text and icons.
    pub error: Rgba,
    /// Success text and icons.
    pub success: Rgba,
    /// Warning text.
    pub warning: Rgba,
    /// Destructive button fill.
    pub danger: Rgba,
    /// Destructive hover/row background.
    pub danger_bg: Rgba,
    /// Highlighted dropdown option.
    pub dropdown_selected: Rgba,
    /// Modal backdrop.
    pub backdrop: Rgba,
}

impl Global for Palette {}

impl Palette {
    pub fn from_theme_name(name: &str) -> Self {
        match name {
            "light" => Self::light(),
            "high-contrast" => Self::high_contrast(),
            _ => Self::dark(),
        }
    }

    pub fn dark() -> Self {
        Self {
            is_light: false,
            background: rgb(0x1e1e1e),
            surface: rgb(0x252526),
            surface_alt: rgb(0x2a2a2c),
            panel: rgb(0x2d2d30),
            tab_inactive: rgb(0x333337),
            button: rgb(0x3a3a3d),
            border: rgb(0x3e3e42),
            border_strong: rgb(0x4a4a4e),
            hover: rgb(0x4a4a4e),
            selection: rgb(0x094771),
            accent: rgb(0x007acc),
            accent_hover: rgb(0x1a8ad4),
            on_accent: rgb(0xffffff),
            accent_text: rgb(0x9cdcfe),
            text: rgb(0xdddddd),
            text_strong: rgb(0xffffff),
            text_secondary: rgb(0xcccccc),
            text_muted: rgb(0x858585),
            text_dim: rgb(0x6a6a6a),
            text_inactive_tab: rgb(0xb0b0b0),
            error: rgb(0xf14c4c),
            success: rgb(0x4ec9b0),
            warning: rgb(0xd7ba7d),
            danger: rgb(0xc42b1c),
            danger_bg: rgb(0x3a2020),
            dropdown_selected: rgb(0x37373d),
            backdrop: gpui_kit::rgba(0x000000aa),
        }
    }

    pub fn light() -> Self {
        Self {
            is_light: true,
            background: rgb(0xf3f3f3),
            surface: rgb(0xffffff),
            surface_alt: rgb(0xf7f7f7),
            panel: rgb(0xe6e6e6),
            tab_inactive: rgb(0xd6d6d6),
            button: rgb(0xe2e2e2),
            border: rgb(0xc4c4c4),
            border_strong: rgb(0xa8a8a8),
            hover: rgb(0xd4d4d4),
            selection: rgb(0xcce4f7),
            accent: rgb(0x0067b8),
            accent_hover: rgb(0x005a9e),
            on_accent: rgb(0xffffff),
            accent_text: rgb(0x005a9e),
            text: rgb(0x1f1f1f),
            text_strong: rgb(0x000000),
            text_secondary: rgb(0x2b2b2b),
            text_muted: rgb(0x5c5c5c),
            text_dim: rgb(0x8a8a8a),
            text_inactive_tab: rgb(0x4a4a4a),
            error: rgb(0xc42b1c),
            success: rgb(0x0e7a5f),
            warning: rgb(0x8a6100),
            danger: rgb(0xc42b1c),
            danger_bg: rgb(0xf6d5d1),
            dropdown_selected: rgb(0xd9e9f7),
            backdrop: gpui_kit::rgba(0x00000066),
        }
    }

    pub fn high_contrast() -> Self {
        Self {
            is_light: false,
            background: rgb(0x000000),
            surface: rgb(0x0b0b0b),
            surface_alt: rgb(0x121212),
            panel: rgb(0x161616),
            tab_inactive: rgb(0x1f1f1f),
            button: rgb(0x242424),
            border: rgb(0xbfbfbf),
            border_strong: rgb(0xffffff),
            hover: rgb(0x3a3a3a),
            selection: rgb(0x005a9e),
            accent: rgb(0xffff00),
            accent_hover: rgb(0xffff7a),
            on_accent: rgb(0x000000),
            accent_text: rgb(0xffff00),
            text: rgb(0xffffff),
            text_strong: rgb(0xffffff),
            text_secondary: rgb(0xf0f0f0),
            text_muted: rgb(0xc8c8c8),
            text_dim: rgb(0xa0a0a0),
            text_inactive_tab: rgb(0xd6d6d6),
            error: rgb(0xff6b6b),
            success: rgb(0x00ff9d),
            warning: rgb(0xffd700),
            danger: rgb(0xe00000),
            danger_bg: rgb(0x4a1010),
            dropdown_selected: rgb(0x3a3a3a),
            backdrop: gpui_kit::rgba(0x000000cc),
        }
    }

    pub fn current(cx: &App) -> Self {
        cx.try_global::<Palette>().copied().unwrap_or_default()
    }
}

impl Default for Palette {
    fn default() -> Self {
        Self::dark()
    }
}