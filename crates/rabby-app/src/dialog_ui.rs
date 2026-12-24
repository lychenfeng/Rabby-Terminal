//! Shared dialog footer button helpers.
//!
//! `DialogClose`/`DialogAction` wrap their child in a full-size container,
//! which stretches the cancel button across the footer. Wrapping them in a
//! fixed-width container keeps cancel and primary buttons the same compact
//! width and aligned to the trailing edge.

use gpui_kit::component::button::Button;
use gpui_kit::component::dialog::{DialogAction, DialogClose};
use gpui_kit::{div, px, AnyElement, IntoElement, ParentElement, Pixels, SharedString, Styled};

/// Width sized to fit the widest label while keeping both dialog buttons equal.
pub fn button_width(labels: &[&str]) -> Pixels {
    let max_text: f32 = labels
        .iter()
        .map(|label| {
            label
                .chars()
                .map(|ch| if ch.is_ascii() { 7.2 } else { 14.0 })
                .sum::<f32>()
        })
        .fold(0.0, f32::max);
    px((max_text + 32.0).clamp(88.0, 200.0))
}

/// A fixed-width dialog close/cancel button.
pub fn close_button(label: impl Into<SharedString>, width: Pixels) -> AnyElement {
    let label = label.into();
    div()
        .w(width)
        .flex_none()
        .child(DialogClose::new().trigger(move |button| button.label(label).outline().w_full()))
        .into_any_element()
}

/// A fixed-width confirm button that dispatches the dialog's confirm action.
pub fn action_button(button: Button, width: Pixels) -> AnyElement {
    div()
        .w(width)
        .flex_none()
        .child(DialogAction::new().child(button.w_full()))
        .into_any_element()
}
