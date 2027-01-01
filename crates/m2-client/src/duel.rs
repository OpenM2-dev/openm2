//! Duels in `openm2 play` (`docs/specs/ui.md`, "Duels"): what the chat and
//! the whispers say of them. The button is the target window's
//! (`target.rs`).

use m2_core::{DuelEnd, DuelStage, Event};

/// What the chat says when a duel of ours changed, its other player named
/// by `say`; `None` for other events.
pub(crate) fn duel_line(event: &Event, say: impl Fn(&str) -> String) -> Option<String> {
    match event {
        Event::Duel { name, stage, .. } => {
            let name = say(name);
            Some(match stage {
                DuelStage::Asked => format!("You asked {name} for a duel."),
                DuelStage::Asks => challenge(&name),
                DuelStage::Fight => format!("The duel with {name} begins!"),
                DuelStage::Lost => {
                    format!("{name} won the duel. You may take revenge.")
                }
                DuelStage::Won => format!("You won the duel against {name}."),
            })
        }
        Event::DuelOver { name, why, .. } => {
            let name = say(name);
            Some(match why {
                DuelEnd::Left => format!("{name} left: your duel is over."),
                DuelEnd::Party => {
                    format!("You are in one party with {name}: your duel is over.")
                }
                DuelEnd::Idle | DuelEnd::Other(_) => format!("Your duel with {name} is over."),
            })
        }
        _ => None,
    }
}

/// What a player called `name` that asks us for a duel says, in the chat and
/// among its whispers.
pub(crate) fn challenge(name: &str) -> String {
    format!("{name} asks you for a duel: choose them and click Agree to fight.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_turn_of_a_duel_has_its_line() {
        let say = |event: &Event| duel_line(event, str::to_uppercase);
        let duel = |stage| {
            say(&Event::Duel {
                vid: 9,
                name: "bob".to_owned(),
                stage,
            })
        };
        let lines = [
            (DuelStage::Asked, "You asked BOB for a duel."),
            (
                DuelStage::Asks,
                "BOB asks you for a duel: choose them and click Agree to fight.",
            ),
            (DuelStage::Fight, "The duel with BOB begins!"),
            (DuelStage::Lost, "BOB won the duel. You may take revenge."),
            (DuelStage::Won, "You won the duel against BOB."),
        ];
        for (stage, line) in lines {
            assert_eq!(duel(stage).as_deref(), Some(line));
        }
        let over = |why| {
            say(&Event::DuelOver {
                vid: 9,
                name: "bob".to_owned(),
                why,
            })
        };
        let lines = [
            (DuelEnd::Idle, "Your duel with BOB is over."),
            (DuelEnd::Left, "BOB left: your duel is over."),
            (
                DuelEnd::Party,
                "You are in one party with BOB: your duel is over.",
            ),
            (DuelEnd::Other(9), "Your duel with BOB is over."),
        ];
        for (why, line) in lines {
            assert_eq!(over(why).as_deref(), Some(line));
        }
        assert_eq!(say(&Event::ShopClosed), None);
    }
}
