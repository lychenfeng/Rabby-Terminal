//! Small shared UI building blocks: blinking text caret and select dropdown menus.

use std::ops::Range;
use std::time::Duration;

use gpui_kit::{
    anchored, canvas, deferred, div, point, px, size, Animation, AnimationExt, AnyElement,
    AnchoredPositionMode, Bounds, Canvas, ClickEvent, Context, Div, ElementId,
    ElementInputHandler, Entity, EntityInputHandler, FocusHandle, InteractiveElement,
    IntoElement, ParentElement, Pixels, Point, Rgba, SharedString, StatefulInteractiveElement,
    Styled, UTF16Selection, Window,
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
    marked: Option<Range<usize>>,
    caret_id: impl Into<ElementId>,
    caret_color: Rgba,
) -> Div {
    let caret_id = caret_id.into();
    let row = div().flex().flex_row().items_center();
    if focused && is_placeholder {
        return row.child(caret(caret_id, caret_color)).child(display);
    }
    if !focused {
        return row.child(display);
    }
    let valid_marked = marked.filter(|range| {
        range.start < range.end
            && range.end <= display.len()
            && display.is_char_boundary(range.start)
            && display.is_char_boundary(range.end)
    });
    let content = if let Some(range) = valid_marked {
        let before = display[..range.start].to_string();
        let composing = display[range.start..range.end].to_string();
        let after = display[range.end..].to_string();
        div()
            .flex()
            .flex_row()
            .items_center()
            .child(before)
            .child(div().underline().child(composing))
            .child(after)
    } else {
        div().child(display)
    };
    row.child(content).child(caret(caret_id, caret_color))
}


/// Register an IME input handler covering the parent element so native input methods
/// (e.g. macOS Chinese Pinyin) can deliver marked/committed text to `entity`.
///
/// Place inside a `relative()` container; it paints over the container without
/// affecting layout.
pub fn ime_input_handler<V: EntityInputHandler>(
    entity: Entity<V>,
    focus_handle: FocusHandle,
) -> Canvas<()> {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, cx| {
            window.handle_input(
                &focus_handle,
                ElementInputHandler::new(bounds, entity.clone()),
                cx,
            );
        },
    )
    .absolute()
    .top(px(0.0))
    .left(px(0.0))
    .size_full()
}

/// Length of `text` in UTF-16 code units (the unit GPUI IME ranges use).
pub fn text_len_utf16(text: &str) -> usize {
    text.encode_utf16().count()
}

/// Convert a UTF-8 byte offset to a UTF-16 code unit offset, rounding down.
pub fn byte_to_utf16(text: &str, byte_offset: usize) -> usize {
    let mut byte = 0;
    let mut utf16 = 0;
    for ch in text.chars() {
        if byte >= byte_offset {
            break;
        }
        byte += ch.len_utf8();
        utf16 += ch.len_utf16();
    }
    utf16
}

/// Convert a UTF-16 code unit offset to a UTF-8 byte offset, snapping to a char boundary.
pub fn utf16_to_byte(text: &str, utf16_offset: usize) -> usize {
    let mut byte = 0;
    let mut utf16 = 0;
    for ch in text.chars() {
        let next = utf16 + ch.len_utf16();
        if next > utf16_offset {
            break;
        }
        utf16 = next;
        byte += ch.len_utf8();
    }
    byte
}

/// Convert a UTF-16 range to a clamped UTF-8 byte range on char boundaries.
pub fn utf16_range_to_byte(text: &str, range: Range<usize>) -> Range<usize> {
    let start = utf16_to_byte(text, range.start);
    let end = utf16_to_byte(text, range.end).max(start);
    start..end
}

/// Convert a UTF-8 byte range to a clamped UTF-16 range.
pub fn byte_range_to_utf16(text: &str, range: Range<usize>) -> Range<usize> {
    let end = range.end.min(text.len());
    let start = range.start.min(end);
    let start_utf16 = byte_to_utf16(text, start);
    let end_utf16 = byte_to_utf16(text, end).max(start_utf16);
    start_utf16..end_utf16
}

/// Extract the text for a UTF-16 range (IME query).
pub fn ime_text_for_range(
    text: &str,
    range_utf16: Range<usize>,
    adjusted_range: &mut Option<Range<usize>>,
) -> Option<String> {
    let range = utf16_range_to_byte(text, range_utf16);
    *adjusted_range = Some(byte_range_to_utf16(text, range.clone()));
    Some(text[range].to_string())
}

/// Append-only inputs keep the caret (and selection) at the end of the text.
pub fn ime_selected_text_range(text: &str) -> UTF16Selection {
    let end = text_len_utf16(text);
    UTF16Selection {
        range: end..end,
        reversed: false,
    }
}

/// Convert the stored UTF-8 marked range into the UTF-16 range IMEs expect.
pub fn ime_marked_text_range(text: &str, marked: &Option<Range<usize>>) -> Option<Range<usize>> {
    let range = marked.clone()?;
    let end = range.end.min(text.len());
    let start = range.start.min(end);
    if !text.is_char_boundary(start) || !text.is_char_boundary(end) {
        return None;
    }
    Some(byte_range_to_utf16(text, start..end))
}

/// Where the IME candidate window should appear: just below the input element.
pub fn ime_bounds(element_bounds: Bounds<Pixels>) -> Bounds<Pixels> {
    Bounds::new(
        point(element_bounds.left(), element_bounds.bottom()),
        size(px(1.0), px(1.0)),
    )
}

/// Single-line fields drop control characters (newlines, tabs, etc.).
fn sanitize_ime_text(text: &str) -> String {
    text.chars().filter(|ch| !ch.is_control()).collect()
}

fn resolve_ime_range(
    value: &str,
    marked: &mut Option<Range<usize>>,
    range_utf16: Option<Range<usize>>,
) -> Range<usize> {
    let range = match range_utf16 {
        Some(range) => utf16_range_to_byte(value, range),
        None => marked.take().unwrap_or(value.len()..value.len()),
    };
    let end = range.end.min(value.len());
    let start = range.start.min(end);
    if value.is_char_boundary(start) && value.is_char_boundary(end) {
        start..end
    } else {
        value.len()..value.len()
    }
}

/// Replace text for an IME commit (or paste); clears any marked range.
pub fn ime_replace_text(
    value: &mut String,
    marked: &mut Option<Range<usize>>,
    range_utf16: Option<Range<usize>>,
    new_text: &str,
) {
    let clean = sanitize_ime_text(new_text);
    let range = resolve_ime_range(value, marked, range_utf16);
    value.replace_range(range, &clean);
    *marked = None;
}

/// Replace text for an in-progress IME composition and record the marked range.
pub fn ime_replace_and_mark_text(
    value: &mut String,
    marked: &mut Option<Range<usize>>,
    range_utf16: Option<Range<usize>>,
    new_text: &str,
) {
    let clean = sanitize_ime_text(new_text);
    let range = resolve_ime_range(value, marked, range_utf16);
    let start = range.start;
    value.replace_range(range, &clean);
    *marked = if clean.is_empty() {
        None
    } else {
        Some(start..start + clean.len())
    };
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
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_offsets_handle_chinese_and_emoji() {
        let text = "a你😀b";
        // UTF-8 bytes: a=1, 你=3, 😀=4, b=1 (total 9); UTF-16 units: 1+1+2+1 = 5.
        assert_eq!(text_len_utf16(text), 5);
        assert_eq!(byte_to_utf16(text, 1), 1);
        assert_eq!(byte_to_utf16(text, 4), 2);
        assert_eq!(byte_to_utf16(text, 8), 4);
        assert_eq!(utf16_to_byte(text, 2), 4);
        assert_eq!(utf16_to_byte(text, 4), 8);
        assert_eq!(utf16_range_to_byte(text, 1..4), 1..8);
        assert_eq!(byte_range_to_utf16(text, 1..8), 1..4);
    }

    #[test]
    fn ime_composition_marks_then_commits_chinese() {
        let mut value = String::new();
        let mut marked = None;

        ime_replace_and_mark_text(&mut value, &mut marked, None, "ni");
        assert_eq!(value, "ni");
        assert_eq!(marked, Some(0..2));

        ime_replace_and_mark_text(&mut value, &mut marked, None, "nihao");
        assert_eq!(value, "nihao");
        assert_eq!(marked, Some(0..5));

        ime_replace_text(&mut value, &mut marked, None, "你好");
        assert_eq!(value, "你好");
        assert_eq!(marked, None);

        // Continue composing after existing Chinese text.
        ime_replace_and_mark_text(&mut value, &mut marked, None, "shi");
        assert_eq!(value, "你好shi");
        assert_eq!(marked, Some(6..9));
        ime_replace_text(&mut value, &mut marked, None, "世界");
        assert_eq!(value, "你好世界");
        assert_eq!(marked, None);
    }

    #[test]
    fn ime_ranges_use_utf16_units() {
        let mut value = "你好".to_string();
        let mut marked = None;
        // IME sends UTF-16 ranges: "你好" is 2 code units, 6 UTF-8 bytes.
        let mut adjusted = None;
        let text = ime_text_for_range(&value, 1..2, &mut adjusted).unwrap();
        assert_eq!(text, "好");
        assert_eq!(adjusted, Some(1..2));

        ime_replace_and_mark_text(&mut value, &mut marked, Some(2..2), "吗");
        assert_eq!(value, "你好吗");
        assert_eq!(marked, Some(6..9));
        assert_eq!(
            ime_marked_text_range(&value, &marked),
            Some(2..3)
        );

        let selection = ime_selected_text_range(&value);
        assert_eq!(selection.range, 3..3);
        assert!(!selection.reversed);
    }

    #[test]
    fn ime_replaces_marked_text_and_strips_control_chars() {
        let mut value = "分组".to_string();
        let mut marked = None;
        ime_replace_and_mark_text(&mut value, &mut marked, None, "a\nb");
        assert_eq!(value, "分组ab");
        assert_eq!(marked, Some(6..8));

        // A commit with no explicit range replaces the marked composition.
        ime_replace_text(&mut value, &mut marked, None, "新名称");
        assert_eq!(value, "分组新名称");
        assert_eq!(marked, None);

        // An explicit UTF-16 range replaces only that span.
        ime_replace_text(&mut value, &mut marked, Some(0..2), "旧");
        assert_eq!(value, "旧新名称");
        assert_eq!(marked, None);
    }
}
