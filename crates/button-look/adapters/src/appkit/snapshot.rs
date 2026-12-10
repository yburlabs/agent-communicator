//! The verification mode: draws the button in its states to PNG files, so a
//! person or a test can see it with no screen. Liquid Glass does not draw
//! offscreen, so the snapshots show a solid circle in its place.

use std::path::{Path, PathBuf};

use objc2_foundation::NSPoint;

use button_look_contract::ButtonLook;

use super::{FloatingButton, LookSource, main_thread};

/// Writes `rest.png`, `hover.png` and `after-click.png`, which shows the
/// button listening, into `dir` and gives their paths. The button takes its looks from `source`.
///
/// # Errors
///
/// Gives an error if it is not on the main thread, if `AppKit` cannot draw
/// the panel or if a file cannot be written.
pub fn snapshot(source: Box<dyn LookSource>, dir: &Path) -> Result<Vec<PathBuf>, String> {
    let mtm = main_thread()?;
    std::fs::create_dir_all(dir)
        .map_err(|error| format!("cannot create {}: {error}", dir.display()))?;
    let button = FloatingButton::new(mtm, source);
    button.use_solid_fill(mtm);
    let mut paths = vec![write(&button, dir, "rest")?];
    button.set_hovered(true);
    paths.push(write(&button, dir, "hover")?);
    button.press_at(NSPoint::ZERO);
    button.release();
    paths.push(write(&button, dir, "after-click")?);
    Ok(paths)
}

/// Gives the same look every time, so one look can be drawn in each state.
#[derive(Debug)]
struct Still(ButtonLook);

impl LookSource for Still {
    fn first_look(&mut self) -> ButtonLook {
        self.0
    }

    fn next_look(&mut self) -> Option<ButtonLook> {
        Some(self.0)
    }
}

/// Writes `<serial>-rest.png`, `<serial>-hover.png` and
/// `<serial>-listening.png` into `dir` for each look, and gives their
/// paths.
///
/// # Errors
///
/// Gives an error if it is not on the main thread, if `AppKit` cannot draw
/// the panel or if a file cannot be written.
pub fn snapshot_looks(looks: &[ButtonLook], dir: &Path) -> Result<Vec<PathBuf>, String> {
    let mtm = main_thread()?;
    std::fs::create_dir_all(dir)
        .map_err(|error| format!("cannot create {}: {error}", dir.display()))?;
    let mut paths = Vec::new();
    for look in looks {
        let button = FloatingButton::new(mtm, Box::new(Still(*look)));
        button.use_solid_fill(mtm);
        paths.push(write(&button, dir, &format!("{}-rest", look.serial))?);
        button.set_hovered(true);
        paths.push(write(&button, dir, &format!("{}-hover", look.serial))?);
        button.press_at(NSPoint::ZERO);
        button.release();
        paths.push(write(&button, dir, &format!("{}-listening", look.serial))?);
    }
    Ok(paths)
}

fn write(button: &FloatingButton, dir: &Path, state: &str) -> Result<PathBuf, String> {
    let png = button
        .render_png()
        .ok_or_else(|| format!("AppKit cannot draw the {state} state"))?;
    let path = dir.join(format!("{state}.png"));
    std::fs::write(&path, png)
        .map_err(|error| format!("cannot write {}: {error}", path.display()))?;
    Ok(path)
}
