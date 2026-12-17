//! The launcher's screens, one set for every place it is drawn: their
//! layout and skin (`ui/`), the stages and what each shows ([`Stage`],
//! [`show`]) in the desktop's window or a web page's canvas ([`Host`]),
//! what a click or Enter asks for ([`action`], [`main_action`]), a game's
//! look for them ([`WindowLook`], [`Look`]), and a world list's rules
//! ([`worlds`]).
//!
//! No GPU, no window and no I/O: the launcher's window (`m2-launcher`) and
//! a page's canvas (`m2-web`) draw these screens and do what they ask, and
//! the tests check every stage as it is.

mod look;
mod screen;
pub mod worlds;

pub use look::{MAX_PICTURE, MAX_WINDOW_NAME, Rgb, VERSION_WINDOW, WindowLook, WindowTable};
pub use screen::{
    Action, Host, LAYOUT, Look, PICTURE, ROWS, SIZE, SKIN, SaveRow, Stage, action, main_action,
    new_ui, page, readable_on, show,
};

/// The share of the way done, from 0 to 1, for a gauge; none when there
/// is nothing to measure.
pub fn share(done: u64, total: u64) -> Option<f32> {
    (total > 0).then(|| (done.min(total) as f64 / total as f64) as f32)
}

/// A size for people: bytes, kB, MB or GB.
pub fn size_text(bytes: u64) -> String {
    match bytes {
        0..1_000 => format!("{bytes} bytes"),
        1_000..1_000_000 => format!("{:.1} kB", bytes as f64 / 1e3),
        1_000_000..1_000_000_000 => format!("{:.1} MB", bytes as f64 / 1e6),
        _ => format!("{:.2} GB", bytes as f64 / 1e9),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gauge_never_goes_past_the_end() {
        assert_eq!(share(0, 0), None);
        assert_eq!(share(0, 10), Some(0.0));
        assert_eq!(share(5, 10), Some(0.5));
        assert_eq!(share(12, 10), Some(1.0));
    }

    #[test]
    fn sizes_read_as_people_say_them() {
        assert_eq!(size_text(999), "999 bytes");
        assert_eq!(size_text(1_500), "1.5 kB");
        assert_eq!(size_text(2_340_000), "2.3 MB");
        assert_eq!(size_text(1_250_000_000), "1.25 GB");
    }
}
