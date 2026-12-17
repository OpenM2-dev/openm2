//! The clipboard in the interface's fields: Ctrl+V or Shift+Insert pastes
//! at the caret, Ctrl+C or Ctrl+Insert copies the field's whole text (⌘ in
//! place of Ctrl on macOS, either in a browser). On the desktop it is the
//! system's, and the launcher's window does the same (`m2-launcher`'s
//! `window/clipboard.rs`). In a page it is the browser's: what the player
//! pastes comes in the page's own paste event, and a copy is written while
//! the key is the player's.

use m2_ui::Ui;
use winit::keyboard::{Key, KeyCode, ModifiersState, NamedKey, PhysicalKey};

#[cfg(target_arch = "wasm32")]
pub(crate) use page::PageClipboard;

/// What a key does with the clipboard while a field has the keyboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shortcut {
    /// The clipboard's text into the field.
    Paste,
    /// The field's text into the clipboard.
    Copy,
}

impl Shortcut {
    /// The shortcut a key pressed with these modifiers is, if it is one.
    /// Not with Alt: AltGr, which some layouts type letters with, is
    /// Ctrl+Alt on Windows.
    pub(crate) fn of(logical: &Key, physical: PhysicalKey, held: ModifiersState) -> Option<Self> {
        let command = if cfg!(target_os = "macos") {
            held.super_key()
        } else if cfg!(target_arch = "wasm32") {
            // In a page, either: the browser pastes with its system's
            // own, and the other does nothing there.
            held.control_key() || held.super_key()
        } else {
            held.control_key()
        };
        if held.alt_key() {
            return None;
        }
        if *logical == Key::Named(NamedKey::Insert) {
            return match (command, held.shift_key()) {
                (false, true) => Some(Self::Paste),
                (true, false) => Some(Self::Copy),
                _ => None,
            };
        }
        if !command {
            return None;
        }
        match letter(logical, physical)? {
            'v' => Some(Self::Paste),
            'c' => Some(Self::Copy),
            _ => None,
        }
    }
}

/// The letter a key stands for: what it types on a Latin layout, else the
/// letter at its place on a US keyboard, so Ctrl+V works where the layout
/// types another script.
fn letter(logical: &Key, physical: PhysicalKey) -> Option<char> {
    if let Key::Character(text) = logical {
        let mut chars = text.chars();
        if let (Some(c), None) = (chars.next(), chars.next())
            && c.is_ascii_alphabetic()
        {
            return Some(c.to_ascii_lowercase());
        }
    }
    match physical {
        PhysicalKey::Code(KeyCode::KeyV) => Some('v'),
        PhysicalKey::Code(KeyCode::KeyC) => Some('c'),
        _ => None,
    }
}

/// A clipboard the interface's fields paste from and copy to: the
/// system's on the desktop, the browser's in a page ([`clipboard`]).
pub(crate) trait Clipboard {
    /// Does a shortcut on the field with the keyboard. A note if the
    /// clipboard failed; its text is never in it.
    fn apply(&mut self, shortcut: Shortcut, ui: &mut Ui) -> Option<String>;

    /// Puts what the player pasted since the last frame in the field with
    /// the keyboard, if one has it: a page's paste comes after its key, in
    /// an event of its own. The desktop's pastes at the key.
    fn arrived(&mut self, _ui: &mut Ui) {}
}

/// The clipboard there is: the system's on the desktop; in a browser the
/// browser's, which pastes once it listens to the page's canvas
/// (`PageClipboard::listening`).
pub(crate) fn clipboard() -> Box<dyn Clipboard> {
    #[cfg(not(target_arch = "wasm32"))]
    return Box::new(SystemClipboard::default());
    #[cfg(target_arch = "wasm32")]
    return Box::new(PageClipboard::default());
}

/// The system's clipboard, opened at its first use and kept open: on X11,
/// what was copied lasts only while it is.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
pub(crate) struct SystemClipboard(Option<arboard::Clipboard>);

#[cfg(not(target_arch = "wasm32"))]
impl SystemClipboard {
    fn open(&mut self) -> Result<&mut arboard::Clipboard, arboard::Error> {
        let clipboard = match self.0.take() {
            Some(clipboard) => clipboard,
            None => arboard::Clipboard::new()?,
        };
        Ok(self.0.insert(clipboard))
    }

    /// Its text: none when it is empty or holds no text.
    fn text(&mut self) -> Result<Option<String>, String> {
        match self.open().and_then(|c| c.get_text()) {
            Ok(text) => Ok(Some(text)),
            // Empty, or not text.
            Err(arboard::Error::ContentNotAvailable) => Ok(None),
            Err(error) => Err(error.to_string()),
        }
    }

    /// Puts `text` on it.
    fn set_text(&mut self, text: String) -> Result<(), String> {
        self.open()
            .and_then(|c| c.set_text(text))
            .map_err(|error| error.to_string())
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Clipboard for SystemClipboard {
    fn apply(&mut self, shortcut: Shortcut, ui: &mut Ui) -> Option<String> {
        match shortcut {
            Shortcut::Paste => match self.text() {
                Ok(Some(text)) => {
                    ui.paste(&text);
                    None
                }
                Ok(None) => None,
                Err(error) => Some(format!("pasting from the clipboard: {error}")),
            },
            Shortcut::Copy => {
                let text = ui.copy().filter(|text| !text.is_empty())?;
                self.set_text(text)
                    .err()
                    .map(|error| format!("copying to the clipboard: {error}"))
            }
        }
    }
}

/// The browser's clipboard, which a page reads only in the paste event of
/// the player's own paste.
#[cfg(target_arch = "wasm32")]
mod page {
    use std::cell::RefCell;
    use std::rc::Rc;

    use m2_ui::Ui;
    use wasm_bindgen::JsCast;
    use wasm_bindgen::closure::Closure;
    use wasm_bindgen_futures::JsFuture;
    use web_sys::{ClipboardEvent, Element, Event, EventTarget, HtmlCanvasElement, KeyboardEvent};
    use winit::keyboard::{Key, KeyCode, ModifiersState, NamedKey, NativeKeyCode, PhysicalKey};

    use super::{Clipboard, Shortcut};

    /// The browser's clipboard in a page. The browser's paste keys go to
    /// the browser (winit takes every other key of the canvas's), and what
    /// it pastes waits for the next frame. A copy is written at the key,
    /// while the browser counts it as the player's.
    #[derive(Default)]
    pub(crate) struct PageClipboard {
        /// What the page's paste events brought since the last frame.
        pasted: Rc<RefCell<Vec<String>>>,
        /// The page's listeners, taken off when it goes.
        listeners: Vec<Listener>,
    }

    impl PageClipboard {
        /// The clipboard of the game in `canvas`: it pastes what the
        /// player pastes while the canvas has the keyboard.
        pub(crate) fn listening(canvas: &HtmlCanvasElement) -> Self {
            let mut clipboard = Self::default();
            let Some(window) = web_sys::window() else {
                return clipboard;
            };
            // Before winit's own listener, which takes the key from the
            // browser.
            let keys = {
                let canvas = canvas.clone();
                Listener::add(&window, "keydown", true, move |event: KeyboardEvent| {
                    if has_keyboard(&canvas) && shortcut(&event) == Some(Shortcut::Paste) {
                        event.stop_immediate_propagation();
                    }
                })
            };
            // The browser sends it to the page's body: the canvas has no
            // text to select.
            let pastes = {
                let (canvas, pasted) = (canvas.clone(), Rc::clone(&clipboard.pasted));
                Listener::add(&window, "paste", false, move |event: ClipboardEvent| {
                    if !has_keyboard(&canvas) {
                        return;
                    }
                    event.prevent_default();
                    let text = event
                        .clipboard_data()
                        .and_then(|data| data.get_data("text/plain").ok());
                    if let Some(text) = text.filter(|text| !text.is_empty()) {
                        pasted.borrow_mut().push(text);
                    }
                })
            };
            clipboard.listeners = vec![keys, pastes];
            clipboard
        }
    }

    impl Clipboard for PageClipboard {
        fn apply(&mut self, shortcut: Shortcut, ui: &mut Ui) -> Option<String> {
            match shortcut {
                // The page's paste event brings it.
                Shortcut::Paste => None,
                Shortcut::Copy => {
                    let text = ui.copy().filter(|text| !text.is_empty())?;
                    write(&text)
                        .err()
                        .map(|error| format!("copying to the clipboard: {error}"))
                }
            }
        }

        fn arrived(&mut self, ui: &mut Ui) {
            let pasted = std::mem::take(&mut *self.pasted.borrow_mut());
            for text in pasted {
                ui.paste(&text);
            }
        }
    }

    /// True while `canvas` has the page's keyboard.
    fn has_keyboard(canvas: &HtmlCanvasElement) -> bool {
        let canvas: &Element = canvas;
        let focused = web_sys::window()
            .and_then(|window| window.document())
            .and_then(|document| document.active_element());
        focused.as_ref() == Some(canvas)
    }

    /// The shortcut a key of the page's is, as winit gives its keys.
    fn shortcut(event: &KeyboardEvent) -> Option<Shortcut> {
        let key = event.key();
        let logical = match key.as_str() {
            "Insert" => Key::Named(NamedKey::Insert),
            typed => Key::Character(typed.into()),
        };
        let physical = match event.code().as_str() {
            "KeyV" => PhysicalKey::Code(KeyCode::KeyV),
            "KeyC" => PhysicalKey::Code(KeyCode::KeyC),
            _ => PhysicalKey::Unidentified(NativeKeyCode::Unidentified),
        };
        let mut held = ModifiersState::empty();
        held.set(ModifiersState::CONTROL, event.ctrl_key());
        held.set(ModifiersState::SHIFT, event.shift_key());
        held.set(ModifiersState::ALT, event.alt_key());
        held.set(ModifiersState::SUPER, event.meta_key());
        Shortcut::of(&logical, physical, held)
    }

    /// Writes `text` to the browser's clipboard. It answers later: a
    /// refusal is said then.
    fn write(text: &str) -> Result<(), String> {
        let window = web_sys::window().ok_or("the page has no window")?;
        let clipboard = window.navigator().clipboard();
        // Only a secure page has it, as only one has WebGPU.
        if clipboard.is_undefined() {
            return Err("the browser gives the page none".into());
        }
        let written = JsFuture::from(clipboard.write_text(text));
        wasm_bindgen_futures::spawn_local(async move {
            if let Err(error) = written.await {
                say!("note: copying to the clipboard: {}", message(&error));
            }
        });
        Ok(())
    }

    /// What the browser said, from what a promise failed with.
    fn message(error: &wasm_bindgen::JsValue) -> String {
        error
            .dyn_ref::<js_sys::Error>()
            .map(|error| String::from(error.message()))
            .or_else(|| error.as_string())
            .unwrap_or_else(|| "the browser refused".into())
    }

    /// A listener of the page's, taken off when it goes.
    struct Listener {
        target: EventTarget,
        kind: &'static str,
        capture: bool,
        closure: Closure<dyn FnMut(Event)>,
    }

    impl Listener {
        /// Calls `handle` on every event `kind` of `target`'s, before the
        /// page's own listeners with `capture`.
        fn add<E: JsCast + 'static>(
            target: &EventTarget,
            kind: &'static str,
            capture: bool,
            mut handle: impl FnMut(E) + 'static,
        ) -> Self {
            let closure = Closure::<dyn FnMut(Event)>::new(move |event: Event| {
                handle(event.unchecked_into())
            });
            // Only a target that isn't one refuses a listener.
            let _ = target.add_event_listener_with_callback_and_bool(
                kind,
                closure.as_ref().unchecked_ref(),
                capture,
            );
            Self {
                target: target.clone(),
                kind,
                capture,
                closure,
            }
        }
    }

    impl Drop for Listener {
        fn drop(&mut self) {
            let _ = self.target.remove_event_listener_with_callback_and_bool(
                self.kind,
                self.closure.as_ref().unchecked_ref(),
                self.capture,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn character(c: &str) -> Key {
        Key::Character(c.into())
    }

    fn with(ctrl: bool, shift: bool, alt: bool) -> ModifiersState {
        let mut held = ModifiersState::empty();
        if ctrl {
            held |= if cfg!(target_os = "macos") {
                ModifiersState::SUPER
            } else {
                ModifiersState::CONTROL
            };
        }
        if shift {
            held |= ModifiersState::SHIFT;
        }
        if alt {
            held |= ModifiersState::ALT;
        }
        held
    }

    #[test]
    fn ctrl_v_and_shift_insert_paste_ctrl_c_and_ctrl_insert_copy() {
        let v = PhysicalKey::Code(KeyCode::KeyV);
        let c = PhysicalKey::Code(KeyCode::KeyC);
        let insert = PhysicalKey::Code(KeyCode::Insert);
        let of = Shortcut::of;
        assert_eq!(
            of(&character("v"), v, with(true, false, false)),
            Some(Shortcut::Paste)
        );
        assert_eq!(
            of(&character("V"), v, with(true, true, false)),
            Some(Shortcut::Paste)
        );
        assert_eq!(
            of(&character("c"), c, with(true, false, false)),
            Some(Shortcut::Copy)
        );
        let named = Key::Named(NamedKey::Insert);
        assert_eq!(
            of(&named, insert, with(false, true, false)),
            Some(Shortcut::Paste)
        );
        assert_eq!(
            of(&named, insert, with(true, false, false)),
            Some(Shortcut::Copy)
        );
        assert_eq!(of(&named, insert, ModifiersState::empty()), None);
        assert_eq!(
            of(&character("v"), v, ModifiersState::empty()),
            None,
            "typing v"
        );
        assert_eq!(
            of(&character("v"), v, with(true, false, true)),
            None,
            "AltGr"
        );
        assert_eq!(
            of(
                &character("x"),
                PhysicalKey::Code(KeyCode::KeyX),
                with(true, false, false)
            ),
            None
        );
    }

    #[test]
    fn the_letter_typed_counts_and_the_place_where_it_isnt_latin() {
        let ctrl = with(true, false, false);
        // Dvorak: the key at V's place types K.
        assert_eq!(
            Shortcut::of(&character("k"), PhysicalKey::Code(KeyCode::KeyV), ctrl),
            None
        );
        assert_eq!(
            Shortcut::of(&character("v"), PhysicalKey::Code(KeyCode::Period), ctrl),
            Some(Shortcut::Paste)
        );
        // Russian: the key at V's place types м.
        assert_eq!(
            Shortcut::of(&character("м"), PhysicalKey::Code(KeyCode::KeyV), ctrl),
            Some(Shortcut::Paste)
        );
        assert_eq!(
            Shortcut::of(&character("с"), PhysicalKey::Code(KeyCode::KeyC), ctrl),
            Some(Shortcut::Copy)
        );
    }
}
