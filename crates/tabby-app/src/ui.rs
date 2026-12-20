//! Small shared UI building blocks: blinking text caret and select dropdown menus.

use std::time::Duration;

use gpui::{
    anchored, deferred, div, point, px, Animation, AnimationExt, AnyElement,
    AnchoredPositionMode, ClickEvent, Context, Div, ElementId, InteractiveElement, IntoElement,
    ParentElement, Pixels, Point, Rgba, SharedString, StatefulInteractiveElement, Styled, Window,
};

/// Full blink period of a text caret (half of it visible, half hidden).
const CARET_BLINK_PERIOD: Duration = Duration::from_millis(1060);

/// State for an open select dropdown: which control opened it and where.
#[derive(Debug, Clone, Copy)]
pub struct DropdownState {
    /// Stable id of the select control that owns the menu.
    pub id: &'static str,
    /// Click position in window coordinates, used as the anchor for the menu.
    pub position: Point<Pixels>,
}

/// Build the inline content of a custom text input: its text (or placeholder) plus a
/// blinking caret when focused.
///
/// The app's custom inputs are append-only, so the caret is always drawn at the end of
/// the value. Empty fields show the caret before the placeholder.
pub fn input_text(
    display: String,
    is_placeholder: bool,
    focused: bool,
    caret_id: impl Into<ElementId>,
    caret_color: Rgba,
) -> Div {
    let caret_id = caret_id.into();
    let row = div().flex().flex_row().items_center();
    if focused && is_placeholder {
        row.child(caret(caret_id, caret_color)).child(display)
    } else if focused {
        row.child(display).child(caret(caret_id, caret_color))
    } else {
        row.child(display)
    }
}

fn caret(id: ElementId, color: Rgba) -> impl IntoElement {
    div()
        .w(px(1.0))
        .h(px(16.0))
        .flex_none()
        .bg(color)
        .with_animation(
            id,
            Animation::new(CARET_BLINK_PERIOD)
                .repeat_synced()
                .with_steps(2),
            |el, delta| el.opacity(if delta < 0.5 { 1.0 } else { 0.0 }),
        )
}

/// Render a select dropdown menu with a click-away backdrop.
///
/// The menu is positioned in window coordinates at `state.position` so it can escape
/// scrolling containers, and is painted above the rest of the view via `deferred`.
pub fn render_dropdown<V: 'static>(
    cx: &mut Context<V>,
    state: DropdownState,
    width: f32,
    options: Vec<(String, bool)>,
    on_select: impl Fn(&mut V, usize, &mut Window, &mut Context<V>) + Clone + 'static,
    on_dismiss: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
) -> AnyElement {
    let palette = crate::theme::Palette::current(cx);
    let backdrop = div()
        .id(SharedString::new(format!("{}-backdrop", state.id)))
        .absolute()
        .top(px(0.0))
        .left(px(0.0))
        .size_full()
        .occlude()
        .on_click(cx.listener(move |view, _: &ClickEvent, window, cx| {
            on_dismiss(view, window, cx);
        }));

    let items = options
        .into_iter()
        .enumerate()
        .map(|(index, (label, selected))| {
            let on_select = on_select.clone();
            div()
                .id(SharedString::new(format!("{}-option-{}", state.id, index)))
                .px(px(10.0))
                .py(px(6.0))
                .cursor_pointer()
                .text_sm()
                .bg(if selected {
                    palette.dropdown_selected
                } else {
                    palette.panel
                })
                .text_color(if selected {
                    palette.text_strong
                } else {
                    palette.text_secondary
                })
                .hover(|style| style.bg(palette.accent).text_color(palette.on_accent))
                .child(label)
                .on_click(cx.listener(move |view, _, window, cx| {
                    on_select(view, index, window, cx);
                }))
        });

    let menu = div()
        .flex()
        .flex_col()
        .py(px(4.0))
        .w(px(width))
        .bg(palette.panel)
        .rounded(px(6.0))
        .border_1()
        .border_color(palette.border)
        .shadow_lg()
        .occlude()
        .children(items);

    div()
        .absolute()
        .top(px(0.0))
        .left(px(0.0))
        .size_full()
        .child(backdrop)
        .child(deferred(
            anchored()
                .position_mode(AnchoredPositionMode::Window)
                .position(state.position + point(px(0.0), px(4.0)))
                .child(menu),
        ))
        .into_any_element()
}