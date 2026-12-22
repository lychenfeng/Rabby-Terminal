//! Applies the appearance theme setting to the gpui-kit theme system.

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{rgb, App, Hsla};

fn color(value: u32) -> Hsla {
    Hsla::from(rgb(value))
}

/// Switch the gpui-kit theme to match the given appearance setting name.
pub fn apply(cx: &mut App, name: &str) {
    match name {
        "light" => {
            Theme::change(ThemeMode::Light, None, cx);
        }
        "high-contrast" => {
            Theme::change(ThemeMode::Dark, None, cx);
            Theme::update(cx, |theme| {
                theme.background = color(0x000000);
                theme.foreground = color(0xffffff);
                theme.border = color(0xbfbfbf);
                theme.input = color(0xffffff);
                theme.primary = color(0xffff00);
                theme.primary_foreground = color(0x000000);
                theme.primary_hover = color(0xffff7a);
                theme.primary_active = color(0xffe600);
                theme.ring = color(0xffff00);
                theme.accent = color(0x3a3a3a);
                theme.accent_foreground = color(0xffffff);
                theme.muted = color(0x161616);
                theme.muted_foreground = color(0xc8c8c8);
                theme.secondary = color(0x242424);
                theme.secondary_foreground = color(0xffffff);
                theme.popover = color(0x0b0b0b);
                theme.popover_foreground = color(0xffffff);
                theme.sidebar = color(0x0b0b0b);
                theme.sidebar_foreground = color(0xffffff);
                theme.sidebar_border = color(0xbfbfbf);
                theme.list_hover = color(0x3a3a3a);
                theme.list_active = color(0x005a9e);
                theme.selection = color(0x005a9e);
                theme.tab_bar = color(0x161616);
                theme.tab = color(0x1f1f1f);
                theme.tab_active = color(0x000000);
                theme.danger = color(0xe00000);
                theme.success = color(0x00ff9d);
                theme.warning = color(0xffd700);
            });
        }
        _ => {
            Theme::change(ThemeMode::Dark, None, cx);
        }
    }
}
