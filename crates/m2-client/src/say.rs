//! The game's lines for whoever runs it: what it plays and draws with, and
//! notes on what it got by without. On the desktop they go to stderr, as
//! `openm2 play` prints them; in a browser, where stderr goes nowhere, to
//! the page's console, notes and errors as warnings.

/// Says a line, made as `format!` makes it ([`line`]).
macro_rules! say {
    ($($arg:tt)*) => {
        $crate::say::line(&format!($($arg)*))
    };
}

/// Says `text`.
pub(crate) fn line(text: &str) {
    #[cfg(not(target_arch = "wasm32"))]
    eprintln!("{text}");
    #[cfg(target_arch = "wasm32")]
    {
        let value = text.into();
        if text.starts_with("note:") || text.starts_with("error:") {
            web_sys::console::warn_1(&value);
        } else {
            web_sys::console::log_1(&value);
        }
    }
}
