//! Built-in operating system icons selectable for connection profiles.
//!
//! Icons are embedded as monochrome SVG paths (Simple Icons, CC0 1.0) and
//! painted with the theme color through GPUI's SVG alpha mask.

use gpui_kit::component::Icon;
use gpui_kit::{img, px, AnyElement, Hsla, Image, ImageFormat, ImageSource, IntoElement, Styled};
use std::sync::{Arc, OnceLock};

/// A selectable built-in icon with its stable persistence id.
pub struct IconDef {
    pub id: &'static str,
    pub label: &'static str,
    pub svg: &'static [u8],
}

macro_rules! icon {
    ($id:literal, $label:literal, $file:literal) => {
        IconDef {
            id: $id,
            label: $label,
            svg: include_bytes!(concat!("../../../assets/icons/os/", $file)),
        }
    };
}

/// Built-in operating system icons in picker order.
pub const OS_ICONS: &[IconDef] = &[
    icon!("linux", "Linux", "linux.svg"),
    icon!("ubuntu", "Ubuntu", "ubuntu.svg"),
    icon!("debian", "Debian", "debian.svg"),
    icon!("fedora", "Fedora", "fedora.svg"),
    icon!("archlinux", "Arch Linux", "archlinux.svg"),
    icon!("centos", "CentOS", "centos.svg"),
    icon!("rockylinux", "Rocky Linux", "rockylinux.svg"),
    icon!("opensuse", "openSUSE", "opensuse.svg"),
    icon!("alpinelinux", "Alpine Linux", "alpinelinux.svg"),
    icon!("kalilinux", "Kali Linux", "kalilinux.svg"),
    icon!("raspberrypi", "Raspberry Pi", "raspberrypi.svg"),
    icon!("freebsd", "FreeBSD", "freebsd.svg"),
    icon!("windows", "Windows", "windows.svg"),
    icon!("apple", "macOS", "apple.svg"),
    icon!("android", "Android", "android.svg"),
];

/// Compact, multi-color brand mark used inline in the UI (title bars).
const APP_LOGO_SVG: &[u8] = include_bytes!("../../../assets/icons/app/logo.svg");

static APP_LOGO_IMAGE: OnceLock<Arc<Image>> = OnceLock::new();

/// Render the application logo at the given pixel size.
///
/// Uses `img` (not the monochrome `Icon` mask) so the full-color logo is
/// preserved.
pub fn app_logo(size: f32) -> impl IntoElement {
    let image = APP_LOGO_IMAGE
        .get_or_init(|| Arc::new(Image::from_bytes(ImageFormat::Svg, APP_LOGO_SVG.to_vec())));
    img(ImageSource::from(image.clone()))
        .flex_shrink_0()
        .size(px(size))
}

/// Look up a built-in icon by its persisted id.
pub fn find(id: &str) -> Option<&'static IconDef> {
    OS_ICONS.iter().find(|icon| icon.id == id)
}

/// Render a built-in icon, or `None` when `id` is absent or unknown.
pub fn render(id: Option<&str>, size: f32, color: Hsla) -> Option<AnyElement> {
    let icon = find(id?)?;
    Some(
        Icon::default()
            .data(icon.svg)
            .flex_shrink_0()
            .size(px(size))
            .text_color(color)
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_ids_are_unique_and_lookup_works() {
        let mut ids: Vec<&str> = OS_ICONS.iter().map(|icon| icon.id).collect();
        let total = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), total);
        assert_eq!(find("ubuntu").map(|icon| icon.label), Some("Ubuntu"));
        assert!(find("unknown").is_none());
    }

    #[test]
    fn embedded_svgs_are_non_empty() {
        for icon in OS_ICONS {
            assert!(icon.svg.starts_with(b"<svg"), "{} is not an SVG", icon.id);
        }
        let white = Hsla::from(gpui_kit::rgb(0xffffff));
        assert!(render(None, 16.0, white).is_none());
        assert!(render(Some("missing"), 16.0, white).is_none());
    }
}
