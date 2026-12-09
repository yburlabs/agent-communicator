//! The floating button: its panel, hover look, clicks and drags.

use app::{FloatingButton, main_menu};
use libtest_mimic::Trial;
use objc2::MainThreadMarker;
use objc2_app_kit::NSApplication;
use objc2_foundation::NSPoint;

use crate::trial;

pub(crate) fn trials() -> Vec<Trial> {
    vec![
        trial("button::shows_a_floating_panel", shows_a_floating_panel),
        trial("button::hover_makes_glass_opaque", hover_makes_glass_opaque),
        trial(
            "button::click_shows_the_next_symbol",
            click_shows_the_next_symbol,
        ),
        trial("button::drag_moves_the_panel", drag_moves_the_panel),
        trial("button::menu_has_quit", menu_has_quit),
    ]
}

fn button() -> Result<FloatingButton, String> {
    let mtm = MainThreadMarker::new().ok_or("the test is not on the main thread")?;
    NSApplication::sharedApplication(mtm);
    Ok(FloatingButton::new(mtm))
}

/// Tells if two lengths in points are equal within a rounding error.
fn same(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

fn check(condition: bool, message: &str) -> Result<(), String> {
    if condition {
        Ok(())
    } else {
        Err(message.to_owned())
    }
}

fn shows_a_floating_panel() -> Result<(), String> {
    let button = button()?;
    check(!button.is_visible(), "the panel is hidden before show")?;
    button.show();
    check(button.is_visible(), "the panel is on screen after show")?;
    let size = button.frame().size;
    check(
        same(size.width, 72.0) && same(size.height, 72.0),
        "the panel is 72 by 72 points",
    )
}

fn hover_makes_glass_opaque() -> Result<(), String> {
    let button = button()?;
    check(!button.is_glass_regular(), "the glass is clear at rest")?;
    button.set_hovered(true);
    check(button.is_hovered(), "the button shows its hover look")?;
    check(button.is_glass_regular(), "the glass is regular on hover")?;
    button.set_hovered(true);
    button.set_hovered(false);
    check(
        !button.is_glass_regular(),
        "the glass is clear again after hover",
    )?;
    check(
        same(button.glass_alpha(), 0.6),
        "the glass fades back to 60 percent",
    )
}

fn click_shows_the_next_symbol() -> Result<(), String> {
    let button = button()?;
    let first = button.symbol_name();
    button.press_at(NSPoint::new(10.0, 10.0));
    button.release();
    check(button.symbol_name() != first, "a click changes the symbol")
}

fn drag_moves_the_panel() -> Result<(), String> {
    let button = button()?;
    button.show();
    let before = button.frame().origin;
    let symbol = button.symbol_name();
    button.press_at(NSPoint::new(100.0, 100.0));
    button.drag_to(NSPoint::new(80.0, 120.0));
    button.release();
    let after = button.frame().origin;
    check(
        same(after.x, before.x - 20.0) && same(after.y, before.y + 20.0),
        "the panel follows the mouse",
    )?;
    check(button.symbol_name() == symbol, "a drag is not a click")?;
    button.drag_to(NSPoint::new(0.0, 0.0));
    check(
        button.frame().origin == after,
        "a move with no press does nothing",
    )
}

fn menu_has_quit() -> Result<(), String> {
    let mtm = MainThreadMarker::new().ok_or("the test is not on the main thread")?;
    check(
        main_menu(mtm).numberOfItems() == 1,
        "the menu bar has one app menu",
    )
}
