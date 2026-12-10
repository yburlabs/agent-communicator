//! When the feed shows: hidden, as a mini card beside the button, or as the
//! full panel.
//!
//! Hover on the button shows the mini card. The mini card stays while the
//! pointer is on the button or on the card, and for a short grace time
//! after it leaves both, so a move from the button to the card keeps it. A
//! short rest on the mini card expands it into the full panel. The full
//! panel stays until the user collapses it.

/// What the feed shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Stage {
    /// Nothing.
    #[default]
    Hidden,
    /// The mini card beside the button.
    Mini,
    /// The full panel.
    Full,
}

/// What happened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// The pointer came onto the button.
    ButtonIn,
    /// The pointer left the button.
    ButtonOut,
    /// The pointer came onto the mini card.
    MiniIn,
    /// The pointer left the mini card.
    MiniOut,
    /// The grace time after the pointer left ended.
    GraceOver,
    /// The pointer rested on the mini card long enough.
    DwellOver,
    /// The menu item or the shortcut asks for the full panel.
    Open,
    /// The dash or Escape collapses the panel.
    Collapse,
}

/// The seconds that the mini card stays after the pointer leaves the
/// button and the card.
pub const GRACE_SECONDS: f64 = 0.4;

/// The seconds that the pointer rests on the mini card before it expands.
pub const DWELL_SECONDS: f64 = 0.2;

/// What the shell must do after an event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Step {
    /// What the feed shows now.
    pub stage: Stage,
    /// Start the grace timer: it sends [`Event::GraceOver`] after
    /// [`GRACE_SECONDS`]. A new timer replaces an old one.
    pub start_grace: bool,
    /// Start the dwell timer: it sends [`Event::DwellOver`] after
    /// [`DWELL_SECONDS`]. A new timer replaces an old one.
    pub start_dwell: bool,
}

/// The state of the feed and of the pointer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Reveal {
    stage: Stage,
    over_button: bool,
    over_mini: bool,
}

impl Reveal {
    /// What the feed shows now.
    #[must_use]
    pub const fn stage(self) -> Stage {
        self.stage
    }

    /// Applies `event` and tells what the shell must do.
    pub const fn on(&mut self, event: Event) -> Step {
        let mut start_grace = false;
        let mut start_dwell = false;
        match event {
            Event::ButtonIn => {
                self.over_button = true;
                if matches!(self.stage, Stage::Hidden) {
                    self.stage = Stage::Mini;
                }
            }
            Event::ButtonOut => {
                self.over_button = false;
                start_grace = self.left_mini();
            }
            Event::MiniIn => {
                self.over_mini = true;
                start_dwell = matches!(self.stage, Stage::Mini);
            }
            Event::MiniOut => {
                self.over_mini = false;
                start_grace = self.left_mini();
            }
            Event::GraceOver => {
                if self.left_mini() {
                    self.stage = Stage::Hidden;
                }
            }
            Event::DwellOver => {
                if matches!(self.stage, Stage::Mini) && self.over_mini {
                    self.stage = Stage::Full;
                }
            }
            Event::Open => self.stage = Stage::Full,
            Event::Collapse => {
                self.stage = Stage::Hidden;
                self.over_mini = false;
            }
        }
        Step {
            stage: self.stage,
            start_grace,
            start_dwell,
        }
    }

    /// True if the mini card shows and the pointer is on neither the button
    /// nor the card.
    const fn left_mini(self) -> bool {
        matches!(self.stage, Stage::Mini) && !self.over_button && !self.over_mini
    }
}

#[cfg(test)]
mod tests {
    use super::{Event, Reveal, Stage};

    fn run(events: &[Event]) -> Reveal {
        let mut reveal = Reveal::default();
        for event in events {
            reveal.on(*event);
        }
        reveal
    }

    #[test]
    fn hover_on_the_button_shows_the_mini_card() {
        let mut reveal = Reveal::default();
        assert_eq!(reveal.on(Event::ButtonIn).stage, Stage::Mini);
        assert!(reveal.on(Event::ButtonOut).start_grace);
        assert_eq!(reveal.on(Event::GraceOver).stage, Stage::Hidden);
    }

    #[test]
    fn a_move_from_the_button_to_the_card_keeps_it() {
        let reveal = run(&[
            Event::ButtonIn,
            Event::ButtonOut,
            Event::MiniIn,
            Event::GraceOver,
        ]);
        assert_eq!(reveal.stage(), Stage::Mini);
    }

    #[test]
    fn a_rest_on_the_card_expands_it() {
        let mut reveal = run(&[Event::ButtonIn, Event::ButtonOut]);
        assert!(reveal.on(Event::MiniIn).start_dwell);
        assert_eq!(reveal.on(Event::DwellOver).stage, Stage::Full);
        // A pass over the card does not expand it.
        let passed = run(&[
            Event::ButtonIn,
            Event::MiniIn,
            Event::MiniOut,
            Event::DwellOver,
        ]);
        assert_eq!(passed.stage(), Stage::Mini);
    }

    #[test]
    fn the_full_panel_stays_until_it_collapses() {
        let mut reveal = run(&[Event::Open, Event::ButtonIn, Event::ButtonOut]);
        assert_eq!(reveal.on(Event::GraceOver).stage, Stage::Full);
        assert_eq!(reveal.on(Event::Collapse).stage, Stage::Hidden);
        assert_eq!(reveal.on(Event::ButtonIn).stage, Stage::Mini);
    }
}
