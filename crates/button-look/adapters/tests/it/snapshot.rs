//! The snapshot mode: 3 PNG files, one for each button state.

use button_look_adapters::appkit::snapshot;
use libtest_mimic::Trial;

use crate::looks::TestLooks;
use crate::{check, trial};

pub(crate) fn trials() -> Vec<Trial> {
    vec![trial("snapshot::writes_three_pngs", writes_three_pngs)]
}

fn writes_three_pngs() -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!("button-look-snapshot-{}", std::process::id()));
    let paths = snapshot(Box::new(TestLooks::default()), &dir)?;
    let names: Vec<String> = paths
        .iter()
        .filter_map(|path| path.file_name()?.to_str().map(str::to_owned))
        .collect();
    let all_png = paths
        .iter()
        .all(|path| std::fs::read(path).is_ok_and(|bytes| bytes.starts_with(b"\x89PNG")));
    std::fs::remove_dir_all(&dir).map_err(|error| error.to_string())?;
    check(
        names == ["rest.png", "hover.png", "after-click.png"],
        "3 files, one for each state",
    )?;
    check(all_png, "each snapshot is a PNG file")
}
