//! Select option carrying a domain value alongside its display label.

use gpui_kit::component::searchable_list::SearchableListItem;
use gpui_kit::SharedString;

#[derive(Clone)]
pub struct Choice<T> {
    pub label: SharedString,
    pub value: T,
}

impl<T> Choice<T> {
    pub fn new(label: impl Into<SharedString>, value: T) -> Self {
        Self {
            label: label.into(),
            value,
        }
    }
}

impl<T: Clone + PartialEq + 'static> SearchableListItem for Choice<T> {
    type Value = T;

    fn title(&self) -> SharedString {
        self.label.clone()
    }

    fn value(&self) -> &Self::Value {
        &self.value
    }
}
