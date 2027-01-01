//! The window that asks how many (`docs/specs/ui.md`, "How many"): how many
//! of a stack to take onto the pointer, how much of our gold, how many
//! times to buy a good of the shop, or what one of our own costs. It asks over the pointer, starts at one,
//! and never answers more than there is.

use m2_core::ShopGood;
use m2_ui::Ui;

use crate::interface::ids;
use crate::inventory::{Spot, grouped};
use crate::stall::Ware;

/// Space between the pointer and the window over it, in layout pixels.
const OVER_POINTER: f32 = 20.0;

/// What is counted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Counted {
    /// Pieces of an item, to take onto the pointer.
    Stack {
        /// Its slot, in the bag, worn, or in our storeroom.
        spot: Spot,
        /// What lay there when asked.
        vnum: u32,
    },
    /// Our gold, to take onto the pointer.
    Gold,
    /// How many times to buy a good of the open shop.
    Buy {
        /// Its place.
        position: u8,
        /// What lay there when asked.
        good: ShopGood,
    },
    /// Our gold, to give in the open trade: none of it too, which takes back
    /// what was in it.
    Offer,
    /// The gold an item is to cost in the shop of our own we set up, all of
    /// its stack together.
    Price(Ware),
}

/// The window's state between frames.
#[derive(Debug, Default)]
pub(crate) struct AmountWindow {
    asked: Option<(Counted, u32)>,
}

impl AmountWindow {
    /// Asks how many of `what`, one to `most`, over the pointer. Nothing is
    /// asked when there is none, but of gold to give: none of it is an
    /// answer.
    pub fn ask(&mut self, ui: &mut Ui, what: Counted, most: u32) {
        if most == 0 && what != Counted::Offer {
            return;
        }
        self.asked = Some((what, most));
        let title = match what {
            Counted::Gold | Counted::Offer => "How much gold?".to_owned(),
            Counted::Buy { good, .. } if good.count > 1 => {
                format!("How many times {}?", good.count)
            }
            Counted::Price(ware) if ware.count > 1 => {
                format!("Price for all {}", ware.count)
            }
            Counted::Price(_) => "Price".to_owned(),
            Counted::Stack { .. } | Counted::Buy { .. } => "How many?".to_owned(),
        };
        ui.set_text(ids::AMOUNT_TITLE, &title);
        ui.set_text(ids::AMOUNT_VALUE, "1");
        show_most(ui, what, most);
        if let (Some((x, y)), Some(size)) = (ui.pointer(), ui.rect(ids::AMOUNT)) {
            let scale = ui.scale();
            let at = (
                (x - size.w / 2.0) / scale,
                (y - size.h) / scale - OVER_POINTER,
            );
            ui.set_pos(ids::AMOUNT, at);
        }
        ui.put_home(ids::AMOUNT);
        ui.set_visible(ids::AMOUNT, true);
        ui.raise(ids::AMOUNT);
        ui.focus(ids::AMOUNT_VALUE);
        ui.choose_text(ids::AMOUNT_VALUE);
    }

    /// What it asks about, while it does.
    pub fn asked(&self) -> Option<Counted> {
        self.asked.map(|(what, _)| what)
    }

    /// The most there may be now, `None` when what it asks about is gone:
    /// the window says so, and goes when there is nothing to answer any more.
    pub fn follow(&mut self, ui: &mut Ui, most: Option<u32>) {
        let Some((what, before)) = &mut self.asked else {
            return;
        };
        match most.filter(|most| *most > 0 || *what == Counted::Offer) {
            None => {
                self.close(ui);
            }
            Some(most) if *before != most => {
                *before = most;
                show_most(ui, *what, most);
            }
            Some(_) => {}
        }
    }

    /// OK: what was counted and how many, at most what there is. `None` for
    /// nothing asked, and for zero but of gold to give.
    pub fn answer(&mut self, ui: &mut Ui) -> Option<(Counted, u32)> {
        let typed = ui.text(ids::AMOUNT_VALUE).unwrap_or_default();
        // Digits only: a number too large to read is more than there is.
        let typed = match typed {
            "" => 0,
            digits => digits.parse().unwrap_or(u32::MAX),
        };
        let (what, most) = self.asked?;
        self.close(ui);
        (typed > 0 || what == Counted::Offer).then(|| (what, typed.min(most)))
    }

    /// Closes it without an answer. False if it asked nothing.
    pub fn close(&mut self, ui: &mut Ui) -> bool {
        ui.set_visible(ids::AMOUNT, false);
        self.asked.take().is_some()
    }
}

/// Writes the most there may be beside the field; what a price is in, which
/// has none that says anything.
fn show_most(ui: &mut Ui, what: Counted, most: u32) {
    let text = match what {
        Counted::Price(_) => "gold".to_owned(),
        _ => format!("/ {}", grouped(most)),
    };
    ui.set_text(ids::AMOUNT_MOST, &text);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interface::{AMOUNT, SKIN};
    use m2_ui::{Fonts, Layout, Rect, Skins};

    const STACK: Counted = Counted::Stack {
        spot: (m2_core::Window::Inventory, 7),
        vnum: 27_001,
    };

    fn ui() -> Ui {
        let mut ui = Ui::new(Skins::parse(SKIN).unwrap(), Fonts::empty());
        ui.add(&Layout::parse(AMOUNT).unwrap()).unwrap();
        ui.layout(1280.0, 800.0);
        ui
    }

    #[test]
    fn it_asks_over_the_pointer_and_answers_at_most_what_there_is() {
        let (mut ui, mut window) = (ui(), AmountWindow::default());
        ui.pointer_moved(600.0, 500.0);
        window.ask(&mut ui, STACK, 150);
        ui.layout(1280.0, 800.0);
        assert!(ui.is_visible(ids::AMOUNT));
        assert_eq!(
            ui.rect(ids::AMOUNT),
            Some(Rect::new(505.0, 376.0, 190.0, 104.0))
        );
        assert_eq!(ui.focused(), Some(ids::AMOUNT_VALUE));
        assert_eq!(ui.text(ids::AMOUNT_VALUE), Some("1"));
        assert_eq!(ui.text(ids::AMOUNT_MOST), Some("/ 150"));
        // What is typed takes the one's place.
        ui.text_input("40");
        assert_eq!(window.answer(&mut ui), Some((STACK, 40)));
        assert!(!ui.is_visible(ids::AMOUNT));
        assert_eq!(window.answer(&mut ui), None, "answered once");
        for (typed, answer) in [
            ("999", Some((STACK, 150))),
            ("9999999999", Some((STACK, 150))),
            ("0", None),
            ("000", None),
        ] {
            window.ask(&mut ui, STACK, 150);
            ui.text_input(typed);
            assert_eq!(window.answer(&mut ui), answer, "{typed}");
            assert_eq!(window.asked(), None);
        }
        window.ask(&mut ui, STACK, 150);
        ui.key(m2_ui::Key::Backspace);
        assert_eq!(window.answer(&mut ui), None, "nothing typed");
    }

    #[test]
    fn it_follows_what_there_is_and_goes_with_it() {
        let (mut ui, mut window) = (ui(), AmountWindow::default());
        window.ask(&mut ui, Counted::Gold, 0);
        assert!(!ui.is_visible(ids::AMOUNT), "no gold, no question");
        window.ask(&mut ui, Counted::Gold, 2_000_000);
        assert_eq!(ui.text(ids::AMOUNT_TITLE), Some("How much gold?"));
        assert_eq!(ui.text(ids::AMOUNT_MOST), Some("/ 2,000,000"));
        window.follow(&mut ui, Some(30));
        assert_eq!(ui.text(ids::AMOUNT_MOST), Some("/ 30"));
        ui.text_input("50");
        assert_eq!(window.answer(&mut ui), Some((Counted::Gold, 30)));
        window.ask(&mut ui, Counted::Gold, 30);
        window.follow(&mut ui, Some(0));
        assert!(!ui.is_visible(ids::AMOUNT));
        assert!(!window.close(&mut ui));
        // Gold in a trade is taken back with an empty purse too; the
        // question goes with the trade.
        window.ask(&mut ui, Counted::Offer, 30);
        window.follow(&mut ui, Some(0));
        assert_eq!(ui.text(ids::AMOUNT_MOST), Some("/ 0"));
        ui.text_input("5");
        assert_eq!(window.answer(&mut ui), Some((Counted::Offer, 0)));
        window.ask(&mut ui, Counted::Offer, 0);
        assert!(ui.is_visible(ids::AMOUNT));
        window.follow(&mut ui, None);
        assert!(!ui.is_visible(ids::AMOUNT));
        // Closed: nothing is answered.
        window.ask(&mut ui, Counted::Gold, 30);
        assert!(window.close(&mut ui));
        assert_eq!(window.answer(&mut ui), None);
    }

    #[test]
    fn a_price_is_asked_for_the_whole_stack() {
        let (mut ui, mut window) = (ui(), AmountWindow::default());
        let ware = |count| {
            Counted::Price(Ware {
                slot: 3,
                vnum: 27_001,
                count,
                made: 0,
                place: 0,
            })
        };
        window.ask(&mut ui, ware(1), 2_000_000_000);
        assert_eq!(ui.text(ids::AMOUNT_TITLE), Some("Price"));
        window.ask(&mut ui, ware(20), 2_000_000_000);
        assert_eq!(ui.text(ids::AMOUNT_TITLE), Some("Price for all 20"));
        assert_eq!(ui.text(ids::AMOUNT_MOST), Some("gold"));
        window.follow(&mut ui, Some(2_000_000_000));
        ui.text_input("9999999999");
        assert_eq!(window.answer(&mut ui), Some((ware(20), 2_000_000_000)));
        // Nothing is given away.
        window.ask(&mut ui, ware(20), 2_000_000_000);
        ui.text_input("0");
        assert_eq!(window.answer(&mut ui), None);
        // The item left the bag: nothing to price.
        window.ask(&mut ui, ware(20), 2_000_000_000);
        window.follow(&mut ui, None);
        assert!(!ui.is_visible(ids::AMOUNT));
    }

    #[test]
    fn at_the_screens_edge_and_scaled_it_stays_on_the_screen() {
        let (mut ui, mut window) = (ui(), AmountWindow::default());
        ui.set_scale(1.5);
        ui.layout(1280.0, 800.0);
        ui.pointer_moved(1270.0, 40.0);
        window.ask(&mut ui, STACK, 5);
        ui.layout(1280.0, 800.0);
        assert_eq!(
            ui.rect(ids::AMOUNT),
            Some(Rect::new(995.0, 0.0, 285.0, 156.0))
        );
        // Dragged away, it asks over the pointer again the next time.
        ui.pointer_moved(1000.0, 5.0);
        assert!(ui.press());
        ui.pointer_moved(300.0, 405.0);
        ui.release();
        ui.pointer_moved(640.0, 600.0);
        window.ask(&mut ui, STACK, 5);
        ui.layout(1280.0, 800.0);
        assert_eq!(
            ui.rect(ids::AMOUNT),
            Some(Rect::new(498.0, 414.0, 285.0, 156.0))
        );
    }
}
