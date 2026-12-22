//! IME handling for password inputs.
//!
//! Native password fields do not accept input-method composition, so keystrokes
//! always arrive as plain characters. GPUI text inputs keep the IME attached;
//! typing letters with a Chinese input method and switching to English
//! mid-composition can leave the pending pinyin committed (or dropped) in the
//! password box, which silently corrupts the stored password. Windows detaches
//! the IME context while a password input is focused; macOS temporarily
//! selects an ASCII-capable input source and restores the previous one when
//! focus leaves the field.

use gpui_kit::component::input::InputState;
use gpui_kit::{App, Entity, Subscription, Window};
use std::cell::Cell;
use std::rc::Rc;

/// Shared switch deciding whether a bound input currently behaves as a
/// password field. Dynamic fields, such as the sync credentials whose secrecy
/// depends on the selected backend, flip it at runtime.
#[derive(Clone)]
pub(crate) struct PasswordImeSwitch(Rc<Cell<bool>>);

impl PasswordImeSwitch {
    pub(crate) fn new(active: bool) -> Self {
        Self(Rc::new(Cell::new(active)))
    }

    pub(crate) fn set(&self, active: bool) {
        self.0.set(active);
    }

    #[allow(dead_code)]
    fn get(&self) -> bool {
        self.0.get()
    }
}

/// Keeps the IME unavailable while a password input has focus.
pub(crate) struct PasswordImeBinding {
    #[allow(dead_code)]
    subscriptions: Vec<Subscription>,
}

impl PasswordImeBinding {
    /// Start binding a password input on the given window.
    ///
    /// The returned binding must be kept alive for as long as the input can be
    /// focused (dropping it removes the focus listeners).
    pub(crate) fn bind(input: &Entity<InputState>, window: &mut Window, cx: &mut App) -> Self {
        Self::bind_with_switch(input, window, cx, PasswordImeSwitch::new(true))
    }

    /// Bind an input whose password status is controlled by `switch`.
    pub(crate) fn bind_with_switch(
        input: &Entity<InputState>,
        window: &mut Window,
        cx: &mut App,
        switch: PasswordImeSwitch,
    ) -> Self {
        #[cfg(target_os = "windows")]
        {
            Self {
                subscriptions: imp::bind(input, window, cx, switch),
            }
        }
        #[cfg(target_os = "macos")]
        {
            Self {
                subscriptions: macos::bind(input, window, cx, switch),
            }
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        {
            let _ = (input, window, cx, switch);
            Self {
                subscriptions: Vec::new(),
            }
        }
    }
}

#[cfg(target_os = "windows")]
mod imp {
    use super::*;
    use gpui_kit::{FocusHandle, Focusable, WeakFocusHandle};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::cell::RefCell;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Input::Ime::{
        ImmAssociateContext, ImmAssociateContextEx, HIMC, IACE_DEFAULT,
    };

    struct PasswordFocus {
        handle: WeakFocusHandle,
        switch: PasswordImeSwitch,
    }

    thread_local! {
        /// Focus handles of all password inputs on the UI thread, used to tell
        /// whether focus moved from one password input directly to another.
        static PASSWORD_FOCUSES: RefCell<Vec<PasswordFocus>> = const { RefCell::new(Vec::new()) };
        /// The IME context detached for a focused password input, together
        /// with the window it belonged to. Restoring the original handle keeps
        /// the user's input method and its Chinese/English mode intact.
        static DETACHED_IME: RefCell<Option<(HWND, HIMC)>> = const { RefCell::new(None) };
    }

    pub(super) fn bind(
        input: &Entity<InputState>,
        window: &mut Window,
        cx: &mut App,
        switch: PasswordImeSwitch,
    ) -> Vec<Subscription> {
        let focus_handle = input.focus_handle(cx);
        PASSWORD_FOCUSES.with(|focuses| {
            focuses.borrow_mut().push(PasswordFocus {
                handle: focus_handle.downgrade(),
                switch: switch.clone(),
            });
        });

        let reassert_handle = focus_handle.clone();
        let focus_in_switch = switch.clone();
        let focus_in = window.on_focus_in(&focus_handle, cx, move |window, _cx| {
            if !focus_in_switch.get() {
                return;
            }
            set_ime_enabled(window, false);
            // GPUI re-associates the IME context after a draw whenever the
            // window gains its first focused text input, which can undo the
            // detachment from the focus listener. Re-assert it over the next
            // frames so the platform's sync settles on the detached context.
            reassert_frames(window, &reassert_handle, 2, focus_in_switch.clone());
        });

        let focus_out = window.on_focus_out(&focus_handle, cx, move |_, window, _cx| {
            if !password_input_focused(window) {
                set_ime_enabled(window, true);
            }
        });

        vec![focus_in, focus_out]
    }

    fn reassert_frames(
        window: &mut Window,
        focus_handle: &FocusHandle,
        remaining: u8,
        switch: PasswordImeSwitch,
    ) {
        if remaining == 0 {
            return;
        }
        let focus_handle = focus_handle.clone();
        window.on_next_frame(move |window, _cx| {
            if !switch.get() || !focus_handle.is_focused(window) {
                return;
            }
            set_ime_enabled(window, false);
            reassert_frames(window, &focus_handle, remaining - 1, switch.clone());
        });
    }

    fn password_input_focused(window: &Window) -> bool {
        PASSWORD_FOCUSES.with(|focuses| {
            let mut focuses = focuses.borrow_mut();
            focuses.retain(|focus| focus.handle.upgrade().is_some());
            focuses.iter().any(|focus| {
                focus.switch.get()
                    && focus
                        .handle
                        .upgrade()
                        .is_some_and(|handle| handle.is_focused(window))
            })
        })
    }

    fn set_ime_enabled(window: &Window, enabled: bool) {
        let Some(hwnd) = window_hwnd(window) else {
            return;
        };
        if enabled {
            let saved = DETACHED_IME.with(|state| state.borrow_mut().take());
            match saved {
                Some((saved_hwnd, context)) if !context.is_invalid() => unsafe {
                    ImmAssociateContext(saved_hwnd, context);
                },
                Some((saved_hwnd, _)) => unsafe {
                    let _ =
                        ImmAssociateContextEx(saved_hwnd, HIMC(std::ptr::null_mut()), IACE_DEFAULT);
                },
                None => {}
            }
        } else {
            DETACHED_IME.with(|state| {
                let mut state = state.borrow_mut();
                if matches!(*state, Some((_, context)) if !context.is_invalid()) {
                    return;
                }
                let context = unsafe { ImmAssociateContext(hwnd, HIMC(std::ptr::null_mut())) };
                *state = Some((hwnd, context));
            });
        }
    }

    fn window_hwnd(window: &Window) -> Option<HWND> {
        let handle = HasWindowHandle::window_handle(window).ok()?;
        match handle.as_raw() {
            RawWindowHandle::Win32(win32) => Some(HWND(win32.hwnd.get() as *mut std::ffi::c_void)),
            _ => None,
        }
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use super::*;
    use gpui_kit::{Focusable, WeakFocusHandle};
    use std::cell::RefCell;
    use std::ffi::c_void;

    #[link(name = "Carbon", kind = "framework")]
    unsafe extern "C" {
        fn TISCopyCurrentKeyboardInputSource() -> *const c_void;
        fn TISCopyCurrentASCIICapableKeyboardInputSource() -> *const c_void;
        fn TISGetInputSourceProperty(
            input_source: *const c_void,
            property_key: *const c_void,
        ) -> *const c_void;
        fn TISSelectInputSource(input_source: *const c_void) -> i32;
        static kTISPropertyInputSourceIsASCIICapable: *const c_void;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFRelease(cf: *const c_void);
        fn CFBooleanGetValue(boolean: *const c_void) -> u8;
    }

    struct PasswordFocus {
        handle: WeakFocusHandle,
        switch: PasswordImeSwitch,
    }

    /// Input source that was active before switching to ASCII for a password
    /// field. Restoring it keeps the user's Chinese/English mode intact.
    struct SavedInputSource(*const c_void);

    thread_local! {
        static PASSWORD_FOCUSES: RefCell<Vec<PasswordFocus>> = const { RefCell::new(Vec::new()) };
        static SAVED_INPUT_SOURCE: RefCell<Option<SavedInputSource>> =
            const { RefCell::new(None) };
    }

    pub(super) fn bind(
        input: &Entity<InputState>,
        window: &mut Window,
        cx: &mut App,
        switch: PasswordImeSwitch,
    ) -> Vec<Subscription> {
        let focus_handle = input.focus_handle(cx);
        PASSWORD_FOCUSES.with(|focuses| {
            focuses.borrow_mut().push(PasswordFocus {
                handle: focus_handle.downgrade(),
                switch: switch.clone(),
            });
        });

        let focus_in_switch = switch.clone();
        let focus_in = window.on_focus_in(&focus_handle, cx, move |_window, _cx| {
            if focus_in_switch.get() {
                lock_ime();
            }
        });

        let focus_out = window.on_focus_out(&focus_handle, cx, move |_, window, _cx| {
            if !password_input_focused(window) {
                unlock_ime();
            }
        });

        vec![focus_in, focus_out]
    }

    fn password_input_focused(window: &Window) -> bool {
        PASSWORD_FOCUSES.with(|focuses| {
            let mut focuses = focuses.borrow_mut();
            focuses.retain(|focus| focus.handle.upgrade().is_some());
            focuses.iter().any(|focus| {
                focus.switch.get()
                    && focus
                        .handle
                        .upgrade()
                        .is_some_and(|handle| handle.is_focused(window))
            })
        })
    }

    fn lock_ime() {
        SAVED_INPUT_SOURCE.with(|saved| {
            if saved.borrow().is_some() {
                return;
            }
            unsafe {
                let current = TISCopyCurrentKeyboardInputSource();
                if current.is_null() {
                    return;
                }
                if is_ascii_capable(current) {
                    CFRelease(current);
                    return;
                }
                let ascii = TISCopyCurrentASCIICapableKeyboardInputSource();
                if ascii.is_null() {
                    CFRelease(current);
                    return;
                }
                if TISSelectInputSource(ascii) == 0 {
                    *saved.borrow_mut() = Some(SavedInputSource(current));
                } else {
                    CFRelease(current);
                }
                CFRelease(ascii);
            }
        });
    }

    fn unlock_ime() {
        SAVED_INPUT_SOURCE.with(|saved| {
            if let Some(previous) = saved.borrow_mut().take() {
                unsafe {
                    TISSelectInputSource(previous.0);
                    CFRelease(previous.0);
                }
            }
        });
    }

    unsafe fn is_ascii_capable(source: *const c_void) -> bool {
        let value = TISGetInputSourceProperty(source, kTISPropertyInputSourceIsASCIICapable);
        !value.is_null() && CFBooleanGetValue(value) != 0
    }
}
