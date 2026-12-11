//! When the feed shows: hidden, as a mini card beside the button, or as the
//! full panel.
//!
//! Hover on the button shows the mini card. The mini card stays while the
//! pointer is on the button or on the card, and for a short grace time
//! after it leaves both, so a move from the button to the card keeps it. A
//! short rest on the mini card expands it into the full panel.
//!
//! The full panel hides when the pointer leaves it, after the same grace
//! time. A panel that the menu or the shortcut opened waits until the
//! pointer has been on it once, so it does not hide before the user
//! reaches it. Escape, the dash and a click outside hide it at once.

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
    /// The pointer came onto the full panel, or near its edge.
    PanelIn,
    /// The pointer left the full panel and its margin.
    PanelOut,
    /// The menu item or the shortcut asks for the full panel.
    Open,
    /// A click on the orb opens the full panel under the pointer.
    OpenHere,
    /// The dash or Escape collapses the panel.
    Collapse,
}

/// The seconds that the mini card, or the full panel, stays after the
/// pointer leaves it.
pub const GRACE_SECONDS: f64 = 0.4;

/// The points around the full panel that still count as on it, so a
/// pointer that slips past the edge does not hide it.
pub const PANEL_MARGIN: f64 = 16.0;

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
    /// The pointer is on what shows beside the button: the orb of the mini
    /// card, or the full panel and its margin.
    over_feed: bool,
    /// The pointer has been on the full panel since it opened, so leaving
    /// it hides the panel.
    reached: bool,
}

impl Reveal {
    /// What the feed shows now.
    #[must_use]
    pub const fn stage(self) -> Stage {
        self.stage
    }

    /// Tells if the pointer is on the full panel or in its margin, as the
    /// last [`Event::PanelIn`] or [`Event::PanelOut`] told.
    #[must_use]
    pub const fn over_panel(self) -> bool {
        matches!(self.stage, Stage::Full) && self.over_feed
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
                start_grace = self.left_mini() || self.left_full();
            }
            Event::MiniIn => {
                self.over_feed = true;
                start_dwell = matches!(self.stage, Stage::Mini);
            }
            Event::MiniOut => {
                self.over_feed = false;
                start_grace = self.left_mini();
            }
            Event::PanelIn => {
                self.over_feed = true;
                self.reached = matches!(self.stage, Stage::Full);
            }
            Event::PanelOut => {
                self.over_feed = false;
                start_grace = self.left_full();
            }
            Event::GraceOver => {
                if self.left_mini() || self.left_full() {
                    self.hide();
                }
            }
            Event::DwellOver => {
                if matches!(self.stage, Stage::Mini) && self.over_feed {
                    self.open(true);
                }
            }
            Event::Open => self.open(false),
            Event::OpenHere => self.open(true),
            Event::Collapse => self.hide(),
        }
        Step {
            stage: self.stage,
            start_grace,
            start_dwell,
        }
    }

    /// Shows the full panel. `here`: the pointer is on the orb, where the
    /// panel grows from, so it counts as on the panel.
    const fn open(&mut self, here: bool) {
        if !matches!(self.stage, Stage::Full) {
            self.reached = here;
            self.over_feed = here;
        }
        self.stage = Stage::Full;
    }

    const fn hide(&mut self) {
        self.stage = Stage::Hidden;
        self.over_feed = false;
        self.reached = false;
    }

    /// True if the mini card shows and the pointer is on neither the button
    /// nor the card.
    const fn left_mini(self) -> bool {
        matches!(self.stage, Stage::Mini) && !self.over_button && !self.over_feed
    }

    /// True if the full panel shows, the pointer has been on it, and it is
    /// now on neither the panel nor the button.
    const fn left_full(self) -> bool {
        matches!(self.stage, Stage::Full) && self.reached && !self.over_feed && !self.over_button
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
    fn a_panel_from_the_menu_waits_for_the_pointer() {
        let mut reveal = run(&[Event::Open, Event::PanelOut]);
        assert_eq!(reveal.on(Event::GraceOver).stage, Stage::Full);
        reveal.on(Event::PanelIn);
        assert!(reveal.on(Event::PanelOut).start_grace);
        assert_eq!(reveal.on(Event::GraceOver).stage, Stage::Hidden);
        assert_eq!(reveal.on(Event::ButtonIn).stage, Stage::Mini);
    }

    #[test]
    fn a_panel_from_the_orb_hides_when_the_pointer_leaves() {
        let mut reveal = run(&[Event::ButtonIn, Event::ButtonOut, Event::MiniIn]);
        assert_eq!(reveal.on(Event::DwellOver).stage, Stage::Full);
        assert!(reveal.on(Event::PanelOut).start_grace);
        assert_eq!(reveal.on(Event::GraceOver).stage, Stage::Hidden);
        let mut clicked = run(&[Event::ButtonIn, Event::ButtonOut, Event::OpenHere]);
        assert!(clicked.on(Event::PanelOut).start_grace);
    }

    #[test]
    fn a_pointer_back_in_the_grace_time_keeps_the_panel() {
        let mut reveal = run(&[Event::Open, Event::PanelIn, Event::PanelOut]);
        reveal.on(Event::PanelIn);
        assert_eq!(reveal.on(Event::GraceOver).stage, Stage::Full);
        // The button beside the panel counts as on it.
        reveal.on(Event::ButtonIn);
        reveal.on(Event::PanelOut);
        assert_eq!(reveal.on(Event::GraceOver).stage, Stage::Full);
        assert_eq!(reveal.on(Event::Collapse).stage, Stage::Hidden);
    }
}
