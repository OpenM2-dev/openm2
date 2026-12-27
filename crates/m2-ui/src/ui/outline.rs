//! What the interface shows, told in words instead of pixels, and where to
//! click what it shows: for a program that plays the game without looking
//! at it (`docs/specs/ui.md`, "Read by a program"). Nothing here changes the
//! interface: whoever reads it clicks as a player does, through
//! [`Ui::pointer_moved`], [`Ui::press`] and [`Ui::release`].

use super::{Ui, Widget, knob_size};
use crate::geometry::Rect;
use crate::slots::SlotItem;

/// A shown node with an id.
#[derive(Debug, Clone, PartialEq)]
pub struct Shown {
    /// Its id.
    pub id: String,
    /// The id of the window it is in; empty if the window has none.
    pub window: String,
    /// What it shows.
    pub shows: Shows,
}

/// What a shown node shows.
#[derive(Debug, Clone, PartialEq)]
pub enum Shows {
    /// A window: the nodes after it are inside it.
    Window,
    /// A text that isn't empty.
    Text(String),
    /// A button.
    Button {
        /// Its label.
        text: String,
        /// It is drawn pressed: the tab that is open, a switch that is on.
        latched: bool,
    },
    /// A text field.
    Field {
        /// What is typed in it; none for a secret field.
        text: Option<String>,
        /// It has the keyboard.
        focused: bool,
    },
    /// A gauge, from 0 to 1.
    Gauge(f32),
    /// A slider, from 0 to 1.
    Slider(f32),
    /// A log's lines, oldest first.
    Log(Vec<String>),
    /// A grid of item slots.
    Slots {
        /// How many cells it has.
        cells: usize,
        /// The items in it, by their top cell.
        items: Vec<(usize, SlotItem)>,
        /// The cell chosen, in a grid to pick from.
        chosen: Option<usize>,
    },
}

/// Which part of a node to click.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Place {
    /// Its middle.
    Middle,
    /// A cell of a slot grid.
    Cell(usize),
    /// Where a slider's knob stands for this value, from 0 to 1.
    Value(f32),
}

/// Why a player can't click a node now.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum OutOfReach {
    /// No node has this id.
    #[error("there is no `{0}`")]
    Unknown(String),
    /// It, or something it is in, is hidden.
    #[error("`{0}` is not shown")]
    Hidden(String),
    /// It takes no clicks: a text, a picture, a gauge.
    #[error("`{0}` takes no clicks")]
    NotForClicks(String),
    /// It is no slot grid, or has no such cell.
    #[error("`{id}` has no cell {cell}")]
    NoCell {
        /// The node.
        id: String,
        /// The cell asked for.
        cell: usize,
    },
    /// It is no slider.
    #[error("`{0}` is no slider")]
    NoSlider(String),
    /// Something else is over all of it.
    #[error("`{id}` is covered by `{by}`")]
    Covered {
        /// The node.
        id: String,
        /// What is over it: a node's id, else its window's.
        by: String,
    },
    /// None of it is on the screen.
    #[error("`{0}` is off the screen")]
    OffScreen(String),
}

impl OutOfReach {
    /// Whether a player could reach it later, as things are: it is hidden,
    /// covered or off the screen, not missing or of another kind.
    pub fn may_pass(&self) -> bool {
        matches!(
            self,
            Self::Hidden(_) | Self::Covered { .. } | Self::OffScreen(_)
        )
    }
}

impl Ui {
    /// Every shown node that has an id and something to say, the topmost
    /// window first, each window's nodes after it in the layout's order.
    /// Plain panels, pictures and empty texts are left out, and so is the
    /// text of a secret field.
    pub fn outline(&self) -> Vec<Shown> {
        let mut shown = Vec::new();
        for window in self.windows.iter().rev() {
            let Some(node) = self.nodes.get(*window) else {
                continue;
            };
            if node.hidden {
                continue;
            }
            let name = node.id.clone().unwrap_or_default();
            if !name.is_empty() {
                shown.push(Shown {
                    id: name.clone(),
                    window: name.clone(),
                    shows: Shows::Window,
                });
            }
            self.outline_of(*window, &name, &mut shown);
        }
        shown
    }

    fn outline_of(&self, index: usize, window: &str, shown: &mut Vec<Shown>) {
        let Some(node) = self.nodes.get(index) else {
            return;
        };
        if node.hidden {
            return;
        }
        if let Some(id) = &node.id
            && let Some(shows) = self.shows(index, &node.widget)
        {
            shown.push(Shown {
                id: id.clone(),
                window: window.to_owned(),
                shows,
            });
        }
        for child in &node.children {
            self.outline_of(*child, window, shown);
        }
    }

    /// What the node `index` shows, if it is worth telling.
    fn shows(&self, index: usize, widget: &Widget) -> Option<Shows> {
        match widget {
            Widget::Group | Widget::Panel { .. } | Widget::Image { .. } => None,
            Widget::Text { text, .. } => (!text.is_empty()).then(|| Shows::Text(text.clone())),
            Widget::Button { text, latched, .. } => Some(Shows::Button {
                text: text.clone(),
                latched: *latched,
            }),
            Widget::Edit(edit) => Some(Shows::Field {
                text: (!edit.secret).then(|| edit.text.clone()),
                focused: self.focus == Some(index),
            }),
            Widget::Gauge { value, .. } => Some(Shows::Gauge(*value)),
            Widget::Slider { value, .. } => Some(Shows::Slider(*value)),
            Widget::Log(log) => Some(Shows::Log(
                log.lines.iter().map(|(line, _)| line.clone()).collect(),
            )),
            Widget::Slots(slots) => Some(Shows::Slots {
                cells: slots.cells(),
                items: slots
                    .items()
                    .map(|(cell, item)| (cell, item.clone()))
                    .collect(),
                chosen: slots.chosen,
            }),
        }
    }

    /// A point of the screen where a click reaches the node `id`, at
    /// `place` of it: its middle, or where that is covered the middle of a
    /// part of it that isn't, however narrow. As placed by the last
    /// [`Ui::layout`] or [`Ui::draw`].
    /// Fails, saying why, where a player couldn't click it either.
    pub fn spot(&self, id: &str, place: Place) -> Result<(f32, f32), OutOfReach> {
        let name = || id.to_owned();
        let index = *self
            .ids
            .get(id)
            .ok_or_else(|| OutOfReach::Unknown(name()))?;
        let node = self
            .nodes
            .get(index)
            .ok_or_else(|| OutOfReach::Unknown(name()))?;
        if !self.is_visible(id) {
            return Err(OutOfReach::Hidden(name()));
        }
        if !node.widget.is_interactive() {
            return Err(OutOfReach::NotForClicks(name()));
        }
        let rect = match (place, &node.widget) {
            (Place::Middle, _) => node.rect,
            (Place::Cell(cell), Widget::Slots(slots)) if cell < slots.cells() => {
                slots.cell_rect(node.rect, cell)
            }
            (Place::Cell(cell), _) => return Err(OutOfReach::NoCell { id: name(), cell }),
            (Place::Value(value), Widget::Slider { knob, .. }) => {
                let rect = node.rect;
                let (width, _) = knob_size(&self.skins, &self.sprites, self.scale, knob, rect);
                let value = if value.is_finite() {
                    value.clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let x = rect.x + width / 2.0 + value * (rect.w - width).max(0.0);
                // This place of it and no other.
                Rect::new(x, rect.y + rect.h / 2.0, 0.0, 0.0)
            }
            (Place::Value(_), _) => return Err(OutOfReach::NoSlider(name())),
        };
        let reached = |(x, y): (f32, f32)| {
            let hit = self.hit(x, y);
            (hit.and_then(|(_, node)| node) == Some(index), hit)
        };
        let middle = (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0);
        let mut over = None;
        if self.screen.contains(middle.0, middle.1) {
            let (reaches, hit) = reached(middle);
            if reaches {
                return Ok(middle);
            }
            over = Some(hit);
        }
        if !over.is_some_and(|hit| self.covered(index, rect, hit)) {
            for part in self.parts(rect) {
                let (reaches, hit) = reached(part);
                if reaches {
                    return Ok(part);
                }
                over = over.or(Some(hit));
            }
        }
        let Some(over) = over else {
            return Err(OutOfReach::OffScreen(name()));
        };
        let named = |index: usize| self.nodes.get(index).and_then(|node| node.id.clone());
        let by = over.and_then(|(window, node)| node.and_then(named).or_else(|| named(window)));
        Err(OutOfReach::Covered {
            id: name(),
            by: by.unwrap_or_else(|| "a window".to_owned()),
        })
    }

    /// Whether the window of `hit` is another than the node `index`'s and
    /// takes every click on `rect` itself, so that no part of it is free:
    /// the usual case of a covered node.
    fn covered(&self, index: usize, rect: Rect, hit: Option<(usize, Option<usize>)>) -> bool {
        let window = match hit {
            Some((window, None)) if !self.path_to(index).contains(&window) => {
                self.nodes.get(window)
            }
            _ => None,
        };
        window.is_some_and(|window| {
            let same = window.rect.intersect(&rect);
            !window.click_through && same.w >= rect.w && same.h >= rect.h
        })
    }

    /// The middles of the parts the edges of other nodes cut `rect` into,
    /// what is off the screen left out, the largest part first. A click
    /// anywhere in one part reaches the same node.
    fn parts(&self, rect: Rect) -> Vec<(f32, f32)> {
        let rect = rect.intersect(&self.screen);
        let (mut across, mut down) = (vec![rect.x, rect.right()], vec![rect.y, rect.bottom()]);
        for (at, node) in self.nodes.iter().enumerate() {
            // Only these take clicks, or keep what is in them from some.
            let counts = node.widget.is_interactive()
                || !node.children.is_empty()
                || self.windows.contains(&at);
            let over = node.rect.intersect(&rect);
            if node.hidden || !counts || over.is_empty() {
                continue;
            }
            across.extend([over.x, over.right()]);
            down.extend([over.y, over.bottom()]);
        }
        let (across, down) = (spans(across), spans(down));
        let mut parts: Vec<(f32, (f32, f32))> = across
            .iter()
            .flat_map(|(x, w)| down.iter().map(move |(y, h)| (w * h, (*x, *y))))
            .collect();
        parts.sort_by(|a, b| b.0.total_cmp(&a.0));
        parts.into_iter().map(|(_, middle)| middle).collect()
    }
}

/// The middle and the length of each span between two of `edges` next to
/// each other. Those under a pixel are left out: no pointer finds them.
fn spans(mut edges: Vec<f32>) -> Vec<(f32, f32)> {
    edges.sort_by(f32::total_cmp);
    edges
        .iter()
        .zip(edges.iter().skip(1))
        .filter(|(from, to)| *to - *from >= 1.0)
        .map(|(from, to)| ((from + to) / 2.0, to - from))
        .collect()
}
