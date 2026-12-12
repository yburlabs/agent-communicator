//! The floating button: its panel, its idle, hover and listening modes,
//! loops, clicks, drags and menu.

use button_look_adapters::appkit::{FloatingButton, main_thread};
use button_look_contract::Throb;
use libtest_mimic::Trial;
use objc2_app_kit::NSEvent;
use objc2_foundation::NSPoint;

use crate::looks::TestLooks;
use crate::{check, trial};

pub(crate) fn trials() -> Vec<Trial> {
    let mut all = look_trials();
    all.extend(menu_trials());
    all
}

fn look_trials() -> Vec<Trial> {
    vec![
        trial("button::shows_a_floating_panel", shows_a_floating_panel),
        trial("button::hits_only_the_circle", hits_only_the_circle),
        trial(
            "button::hover_runs_loops_and_rest_stops_them",
            hover_runs_loops_and_rest_stops_them,
        ),
        trial("button::every_loop_kind_runs", every_loop_kind_runs),
        trial(
            "button::click_listens_with_the_next_look",
            click_listens_with_the_next_look,
        ),
        trial(
            "button::level_swells_only_while_listening",
            level_swells_only_while_listening,
        ),
        trial(
            "button::the_figure_throbs_as_it_sheds",
            the_figure_throbs_as_it_sheds,
        ),
        trial(
            "button::listening_hook_hears_each_click",
            listening_hook_hears_each_click,
        ),
    ]
}

fn menu_trials() -> Vec<Trial> {
    vec![
        trial(
            "button::toggle_item_flips_its_switch",
            toggle_item_flips_its_switch,
        ),
        trial(
            "button::action_menu_is_a_submenu_with_its_items",
            action_menu_is_a_submenu_with_its_items,
        ),
        trial(
            "button::choice_menu_checks_one_line_and_runs_the_choice",
            choice_menu_checks_one_line_and_runs_the_choice,
        ),
        trial(
            "button::choice_menu_grays_a_line_and_updates_it_in_place",
            choice_menu_grays_a_line_and_updates_it_in_place,
        ),
        trial(
            "button::notes_item_shows_status_and_asks_before_it_turns_on",
            notes_item_shows_status_and_asks_before_it_turns_on,
        ),
        trial(
            "button::reduce_motion_only_crossfades",
            reduce_motion_only_crossfades,
        ),
        trial(
            "button::drag_moves_the_panel_and_is_no_click",
            drag_moves_the_panel_and_is_no_click,
        ),
        trial(
            "button::every_figure_family_draws",
            every_figure_family_draws,
        ),
        trial(
            "button::hover_melts_into_another_family",
            hover_melts_into_another_family,
        ),
        trial(
            "button::a_click_freezes_the_figure",
            a_click_freezes_the_figure,
        ),
        trial("button::right_click_has_a_menu", right_click_has_a_menu),
        trial(
            "button::assistive_apps_see_a_button",
            assistive_apps_see_a_button,
        ),
        trial(
            "button::closing_the_menu_rechecks_the_hover",
            closing_the_menu_rechecks_the_hover,
        ),
        trial(
            "button::no_new_look_keeps_the_look",
            no_new_look_keeps_the_look,
        ),
        trial(
            "button::no_other_copy_to_bring_forward",
            no_other_copy_to_bring_forward,
        ),
    ]
}

/// A button that the user cannot see or hit, so a test run shows nothing
/// on the user's screen.
fn button() -> Result<FloatingButton, String> {
    let mtm = main_thread()?;
    objc2_app_kit::NSApplication::sharedApplication(mtm);
    let button = FloatingButton::new(mtm, Box::new(TestLooks::default()));
    button.hide_from_user();
    button.set_reduce_motion(Some(false));
    Ok(button)
}

fn the_figure_throbs_as_it_sheds() -> Result<(), String> {
    let button = button()?;
    let throb = button.throb_hook();
    check(button.figure_throbs() == 0, "no throb at first")?;
    throb(Throb::Repeat {
        begin: 0.0,
        every: 1.8,
        rise: 0.2,
        fall: 0.4,
        strength: 0.5,
    });
    check(
        button.figure_throbs() == 1,
        "the figure throbs at each beat",
    )?;
    throb(Throb::Once {
        begin: 0.0,
        rise: 0.12,
        fall: 0.2,
        strength: 1.0,
    });
    check(button.figure_throbs() == 2, "one throb plays over the beat")?;
    throb(Throb::Stop);
    check(
        button.figure_throbs() == 1,
        "the beat stops, and the one throb plays out",
    )?;
    let still = self::button()?;
    still.set_reduce_motion(Some(true));
    let still_throb = still.throb_hook();
    still_throb(Throb::Repeat {
        begin: 0.0,
        every: 1.8,
        rise: 0.2,
        fall: 0.4,
        strength: 0.5,
    });
    check(
        still.figure_throbs() == 0,
        "under Reduce Motion the figure holds still",
    )
}

/// Clicks the button.
fn click(button: &FloatingButton) {
    button.press_at(NSPoint::ZERO);
    button.release();
}

/// Starts and ends listening: the button shows its next look.
fn next_look(button: &FloatingButton) {
    click(button);
    click(button);
}

/// Tells if two lengths in points are equal within a rounding error.
fn same(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

fn shows_a_floating_panel() -> Result<(), String> {
    let button = button()?;
    check(!button.is_visible(), "the panel is hidden before show")?;
    button.show();
    check(button.is_visible(), "the panel is on screen after show")?;
    check(
        button.is_hidden_from_user(),
        "a test panel is invisible and lets the mouse through",
    )?;
    let size = button.frame().size;
    check(
        same(size.width, 132.0) && same(size.height, 132.0),
        "the panel is 132 by 132 points",
    )
}

fn hits_only_the_circle() -> Result<(), String> {
    let button = button()?;
    check(
        button.is_on_glass(NSPoint::new(66.0, 66.0)),
        "the center is on the glass",
    )?;
    check(
        !button.is_on_glass(NSPoint::new(4.0, 4.0)),
        "a corner is clear and lets clicks through",
    )
}

fn hover_runs_loops_and_rest_stops_them() -> Result<(), String> {
    let button = button()?;
    check(
        !button.is_glass_regular() && button.running_loops() == 0,
        "at rest: clear glass, no hover loops",
    )?;
    check(
        button.aurora_flows() == 5,
        "at rest the aurora drifts: 4 blobs and the turn, with no breath",
    )?;
    check(
        button.figure_flows() == 2,
        "at rest the line and the echo morph, with no comet",
    )?;
    button.set_hovered(true);
    check(
        button.is_hovered() && button.is_glass_regular(),
        "hover makes the glass regular",
    )?;
    check(
        button.running_loops() >= 2,
        "hover runs the primary and secondary loops",
    )?;
    check(
        button.aurora_flows() == 9,
        "on hover 4 blobs drift and breathe, and the field turns",
    )?;
    check(
        button.figure_flows() == 2,
        "on hover the comet runs, and the melts end on their own",
    )?;
    button.set_hovered(true);
    button.set_hovered(false);
    check(
        !button.is_glass_regular(),
        "the glass is clear again after hover",
    )?;
    check(button.running_loops() == 0, "no hover loop runs at rest")?;
    check(button.figure_flows() == 2, "the comet leaves at rest")?;
    check(
        same(button.glass_alpha(), 0.6),
        "the glass fades back to 60 percent",
    )
}

fn every_loop_kind_runs() -> Result<(), String> {
    let button = button()?;
    for _ in 0..5 {
        button.set_hovered(true);
        check(
            button.running_loops() >= 2,
            "each loop kind adds its animation",
        )?;
        button.set_hovered(false);
        next_look(&button);
    }
    Ok(())
}

fn click_listens_with_the_next_look() -> Result<(), String> {
    let button = button()?;
    let first = button.look().serial;
    button.set_hovered(true);
    click(&button);
    check(button.is_listening(), "a click starts listening")?;
    check(
        button.look().serial == first + 1,
        "listening starts with the next look",
    )?;
    check(
        (20..=40).contains(&button.burst_particles()),
        "the click fires 20 to 40 particles",
    )?;
    check(
        button.running_loops() == 0 && button.aurora_flows() == 9,
        "while listening no hover loop runs and the aurora swirls",
    )?;
    check(
        button.figure_flows() == 3,
        "while listening the figure holds its shape, runs its comet and turns",
    )?;
    check(button.is_glass_regular(), "the glass stays lit")?;
    button.set_hovered(false);
    check(
        button.is_listening() && button.is_glass_regular(),
        "the pointer leaving does not end listening",
    )?;
    button.set_hovered(true);
    click(&button);
    check(!button.is_listening(), "the next click ends listening")?;
    check(
        button.look().serial == first + 1,
        "the end of listening keeps the look",
    )?;
    check(
        button.running_loops() >= 2,
        "the hover loops run again after listening",
    )
}

fn level_swells_only_while_listening() -> Result<(), String> {
    let button = button()?;
    button.set_level(1.0);
    check(
        same(button.aurora_swell(), 1.0),
        "a level outside listening does nothing",
    )?;
    click(&button);
    button.set_level(1.0);
    check(
        button.aurora_swell() > 1.2 && button.figure_swell() > 1.2,
        "a loud level swells the listening aurora and figure",
    )?;
    button.set_level(0.0);
    check(
        same(button.aurora_swell(), 1.0) && same(button.figure_swell(), 1.0),
        "silence brings them back",
    )?;
    button.set_level(0.8);
    click(&button);
    check(
        same(button.aurora_swell(), 1.0) && same(button.figure_swell(), 1.0),
        "the end of listening brings the size back",
    )
}

fn listening_hook_hears_each_click() -> Result<(), String> {
    let button = button()?;
    let heard = std::rc::Rc::new(core::cell::RefCell::new(Vec::new()));
    let sink = std::rc::Rc::clone(&heard);
    button.set_on_listening(Box::new(move |listening| sink.borrow_mut().push(listening)));
    next_look(&button);
    click(&button);
    check(
        *heard.borrow() == [true, false, true],
        &format!("the hook hears on, off, on: {:?}", heard.borrow()),
    )
}

fn reduce_motion_only_crossfades() -> Result<(), String> {
    let button = button()?;
    button.set_reduce_motion(Some(true));
    button.set_hovered(true);
    check(button.is_glass_regular(), "the hover look still shows")?;
    check(button.running_loops() == 0, "Reduce Motion runs no loops")?;
    check(
        button.aurora_flows() == 0 && button.figure_flows() == 0,
        "Reduce Motion keeps the aurora and the figure still",
    )?;
    check(button.has_figure(), "Reduce Motion still draws the figure")?;
    click(&button);
    check(
        button.burst_particles() == 0,
        "Reduce Motion fires no burst",
    )?;
    check(
        button.is_listening() && button.aurora_flows() == 0 && button.figure_flows() == 0,
        "Reduce Motion listens with a still aurora and figure",
    )?;
    button.set_level(1.0);
    check(
        same(button.aurora_swell(), 1.0) && same(button.figure_swell(), 1.0),
        "Reduce Motion does not pulse with the level",
    )?;
    click(&button);
    button.set_hovered(false);
    check(!button.is_glass_regular(), "the rest look comes back")
}

fn drag_moves_the_panel_and_is_no_click() -> Result<(), String> {
    let button = button()?;
    button.show();
    let before = button.frame().origin;
    let serial = button.look().serial;
    button.press_at(NSPoint::new(100.0, 100.0));
    button.drag_to(NSPoint::new(80.0, 120.0));
    button.release();
    let after = button.frame().origin;
    check(
        same(after.x, before.x - 20.0) && same(after.y, before.y + 20.0),
        "the panel follows the mouse",
    )?;
    check(button.look().serial == serial, "a drag is not a click")?;
    button.drag_to(NSPoint::new(0.0, 0.0));
    check(
        button.frame().origin == after,
        "a move with no press does nothing",
    )
}

fn every_figure_family_draws() -> Result<(), String> {
    let button = button()?;
    let mut families = std::collections::HashSet::new();
    for _ in 0..4 {
        families.insert(button.look().figure.curve.name());
        button.set_hovered(true);
        check(button.has_figure(), "each figure has a path")?;
        check(
            button.figure_flows() == 2,
            "each figure runs its comet on hover",
        )?;
        button.set_hovered(false);
        next_look(&button);
    }
    check(families.len() == 4, "the test looks cover all 4 families")
}

fn hover_melts_into_another_family() -> Result<(), String> {
    let button = button()?;
    let rest = button.figure_name();
    check(button.figure_steps() == 0, "the figure holds still at rest")?;
    button.set_hovered(true);
    check(
        button.figure_steps() == 1 && button.figure_name() != rest,
        &format!(
            "hover melts {rest} into another family: {}",
            button.figure_name()
        ),
    )?;
    let first = button.figure_name();
    button.set_hovered(false);
    check(
        button.figure_name() == first && button.figure_flows() == 2,
        "idle morphs around the last figure",
    )?;
    button.set_hovered(true);
    check(
        button.figure_steps() == 2 && button.figure_name() != first,
        "the next hover melts on",
    )?;
    button.set_hovered(false);
    button.set_reduce_motion(Some(true));
    button.set_hovered(true);
    check(
        button.figure_steps() == 2,
        "Reduce Motion keeps the figure still on hover",
    )
}

fn a_click_freezes_the_figure() -> Result<(), String> {
    let button = button()?;
    button.set_hovered(true);
    let shown = button.figure_name();
    let steps = button.figure_steps();
    click(&button);
    check(
        button.is_listening() && button.figure_name() == shown,
        &format!(
            "the {shown} figure on screen stays: {}",
            button.figure_name()
        ),
    )?;
    check(
        button.figure_steps() == steps && button.figure_flows() == 3,
        "listening holds the shape: only the comet and the turn run",
    )?;
    button.set_level(1.0);
    check(
        button.figure_swell() > 1.2,
        "the frozen figure swells with the level",
    )?;
    click(&button);
    button.set_hovered(false);
    check(
        !button.is_listening() && button.figure_flows() == 2,
        "after listening the figure morphs as at idle",
    )
}

fn toggle_item_flips_its_switch() -> Result<(), String> {
    use std::cell::Cell;
    use std::rc::Rc;

    use button_look_adapters::appkit::ToggleMenu;

    let button = button()?;
    let on = Rc::new(Cell::new(false));
    let (reader, writer) = (Rc::clone(&on), Rc::clone(&on));
    button.add_toggle_menu(ToggleMenu {
        title: "Headset mic".to_owned(),
        tooltip: "Lowers the sound in the headphones".to_owned(),
        is_on: Box::new(move || reader.get()),
        set: Box::new(move |value| writer.set(value)),
    });
    check(
        button.menu_titles().first().map(String::as_str) == Some("Headset mic"),
        "the item is at the top of the menu",
    )?;
    check(
        button.menu_checks().first() == Some(&false),
        "off: no check mark",
    )?;
    button.choose_menu_item(0);
    check(on.get(), "a click turns the switch on")?;
    check(
        button.menu_checks().first() == Some(&true),
        "on: the check mark shows when the menu opens again",
    )?;
    button.choose_menu_item(0);
    check(!on.get(), "a second click turns it off")?;
    check(
        button.menu_checks().first() == Some(&false),
        "off again: the check mark goes away",
    )
}

fn action_menu_is_a_submenu_with_its_items() -> Result<(), String> {
    use button_look_adapters::appkit::{ActionItem, ActionMenu};

    let button = button()?;
    let item = |title: &str| ActionItem {
        title: title.to_owned(),
        confirm_text: "Sure?".to_owned(),
        agree: "Yes".to_owned(),
        cancel: "No".to_owned(),
        close: "Close".to_owned(),
        run: Box::new(String::new),
    };
    button.add_action_menu(ActionMenu {
        title: "Connect".to_owned(),
        items: vec![item("One"), item("Two")],
    });
    check(
        button.menu_titles().first().map(String::as_str) == Some("Connect"),
        "the submenu item is at the top",
    )?;
    let titles = button.submenu_titles(0);
    check(
        titles == ["One", "Two"],
        &format!("the submenu holds its actions: {titles:?}"),
    )
}

fn choice_menu_checks_one_line_and_runs_the_choice() -> Result<(), String> {
    use std::cell::RefCell;
    use std::rc::Rc;

    use button_look_adapters::appkit::{ChoiceEntry, ChoiceMenu};

    let button = button()?;
    let chosen: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&chosen);
    button.add_choice_menu(ChoiceMenu {
        title: "Voice".to_owned(),
        entries: Box::new(|| {
            vec![
                ChoiceEntry::Item {
                    id: "auto".to_owned(),
                    title: "Auto".to_owned(),
                    checked: false,
                    enabled: true,
                },
                ChoiceEntry::Separator,
                ChoiceEntry::Heading("Русский".to_owned()),
                ChoiceEntry::Item {
                    id: "system:a".to_owned(),
                    title: "Katya (Premium)".to_owned(),
                    checked: true,
                    enabled: true,
                },
            ]
        }),
        confirm: Box::new(|_| None),
        choose: Box::new(move |id| seen.borrow_mut().push(id.to_owned())),
    });
    check(
        button.menu_titles().first().map(String::as_str) == Some("Voice"),
        "the submenu item is at the top",
    )?;
    let titles = button.submenu_titles(0);
    check(
        titles == ["Auto", "", "Русский", "Katya (Premium)"],
        &format!("the submenu holds the lines: {titles:?}"),
    )?;
    check(
        button.submenu_checks(0) == [false, false, false, true],
        "only the chosen line has the check mark",
    )?;
    button.choose_submenu_item(0, 3);
    button.choose_submenu_item(0, 2);
    check(
        *chosen.borrow() == ["system:a"],
        &format!(
            "a click runs the choice, a heading does not: {:?}",
            chosen.borrow()
        ),
    )
}

fn choice_menu_grays_a_line_and_updates_it_in_place() -> Result<(), String> {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use button_look_adapters::appkit::{ChoiceEntry, ChoiceMenu};

    let button = button()?;
    let warming = Rc::new(Cell::new(true));
    let chosen: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
    let (state, seen) = (Rc::clone(&warming), Rc::clone(&chosen));
    button.add_choice_menu(ChoiceMenu {
        title: "Voice".to_owned(),
        entries: Box::new(move || {
            let waiting = state.get();
            vec![ChoiceEntry::Item {
                id: "v".to_owned(),
                title: if waiting { "Voice: loading" } else { "Voice" }.to_owned(),
                checked: false,
                enabled: !waiting,
            }]
        }),
        confirm: Box::new(|_| None),
        choose: Box::new(move |id| seen.borrow_mut().push(id.to_owned())),
    });
    check(
        button.submenu_enabled(0) == [false] && button.submenu_titles(0) == ["Voice: loading"],
        "a voice that loads is gray",
    )?;
    button.choose_submenu_item(0, 0);
    check(chosen.borrow().is_empty(), "a gray line does nothing")?;
    warming.set(false);
    button.refresh_submenu(0);
    check(
        button.submenu_enabled(0) == [true] && button.submenu_titles(0) == ["Voice"],
        "the open menu turns the line on in place",
    )?;
    button.choose_submenu_item(0, 0);
    check(*chosen.borrow() == ["v"], "a ready line runs")
}

fn notes_item_shows_status_and_asks_before_it_turns_on() -> Result<(), String> {
    use std::cell::Cell;
    use std::rc::Rc;

    use button_look_adapters::appkit::{NotesMenu, NotesStatus};

    let button = button()?;
    let calls: Rc<Cell<Option<bool>>> = Rc::new(Cell::new(None));
    let seen = Rc::clone(&calls);
    button.add_notes_menu(NotesMenu {
        title: "Notes".to_owned(),
        consent_text: "Agree?".to_owned(),
        agree: "Yes".to_owned(),
        cancel: "No".to_owned(),
        status: Box::new(|| NotesStatus {
            on: false,
            needs_consent: false,
            line: "paused".to_owned(),
        }),
        set: Box::new(move |on| seen.set(Some(on))),
    });
    let titles = button.menu_titles();
    check(
        titles.first().map(String::as_str) == Some("Notes")
            && titles.get(1).map(String::as_str) == Some("paused"),
        &format!("the menu starts with the switch and its status: {titles:?}"),
    )?;
    button.choose_menu_item(0);
    check(
        calls.get() == Some(true),
        "a click with no consent to ask turns the switch on",
    )
}

fn right_click_has_a_menu() -> Result<(), String> {
    check(
        button()?.has_context_menu(),
        "a right-click opens a menu with Quit",
    )
}

fn no_new_look_keeps_the_look() -> Result<(), String> {
    let button = button()?;
    for _ in 0..8 {
        next_look(&button);
    }
    check(
        button.look().serial == 8,
        "8 starts of listening show serial 8",
    )?;
    click(&button);
    check(
        button.look().serial == 8,
        "a start with no new look keeps the current look",
    )?;
    check(button.is_listening(), "the button listens all the same")
}

fn no_other_copy_to_bring_forward() -> Result<(), String> {
    check(
        !button_look_adapters::appkit::bring_forward("com.example.no-such-app"),
        "an app that does not run is not found",
    )
}

/// The menu tracks the mouse on its own, so the view can miss the exit.
/// Closing it sets the hover from where the pointer is, and with no hover
/// no loop runs.
fn closing_the_menu_rechecks_the_hover() -> Result<(), String> {
    let button = button()?;
    button.set_reduce_motion(Some(false));
    button.set_hovered(true);
    check(button.running_loops() > 0, "loops run while hovered")?;
    button.close_menu();
    let mouse = NSEvent::mouseLocation();
    let origin = button.frame().origin;
    let on_glass = button.is_on_glass(NSPoint::new(mouse.x - origin.x, mouse.y - origin.y));
    check(
        button.is_hovered() == on_glass,
        "the hover follows the pointer after the menu",
    )?;
    check(
        button.is_hovered() || button.running_loops() == 0,
        "no loop runs without a hover",
    )
}

fn assistive_apps_see_a_button() -> Result<(), String> {
    let button = button()?;
    let (role, label, title) = button.accessibility();
    check(
        role == "AXButton",
        &format!("the role is AXButton, not {role}"),
    )?;
    check(
        label.starts_with("Magic button, ") && label.len() > "Magic button, ".len(),
        &format!("the label names the button and its figure: {label}"),
    )?;
    check(
        title == "AgentCommunicator",
        &format!("the panel title is {title}"),
    )?;
    let before = button.look().serial;
    check(
        button.accessibility_press(),
        "an accessibility press is handled",
    )?;
    check(
        button.look().serial != before,
        "an accessibility press is a click",
    )?;
    let (_, after, _) = button.accessibility();
    check(
        after.starts_with("Magic button, listening, "),
        &format!("the label tells that the button listens: {after}"),
    )
}
