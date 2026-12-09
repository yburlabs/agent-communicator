//! The snapshot mode: 3 PNG files, one for each button state.

use app::snapshot;
use libtest_mimic::Trial;
use objc2::MainThreadMarker;
use objc2_app_kit::NSApplication;

use crate::trial;

pub(crate) fn trials() -> Vec<Trial> {
    vec![trial("snapshot::writes_three_pngs", writes_three_pngs)]
}

fn writes_three_pngs() -> Result<(), String> {
    let mtm = MainThreadMarker::new().ok_or("the test is not on the main thread")?;
    NSApplication::sharedApplication(mtm);
    let dir = std::env::temp_dir().join(format!(
        "agent-communicator-snapshot-{}",
        std::process::id()
    ));
    let paths = snapshot(mtm, &dir)?;
    let names: Vec<String> = paths
        .iter()
        .filter_map(|path| path.file_name()?.to_str().map(str::to_owned))
        .collect();
    let all_png = paths
        .iter()
        .all(|path| std::fs::read(path).is_ok_and(|bytes| bytes.starts_with(b"\x89PNG")));
    std::fs::remove_dir_all(&dir).map_err(|error| error.to_string())?;
    if names != ["rest.png", "hover.png", "after-click.png"] {
        return Err(format!("unexpected files: {names:?}"));
    }
    if all_png {
        Ok(())
    } else {
        Err("a snapshot is not a PNG file".to_owned())
    }
}
