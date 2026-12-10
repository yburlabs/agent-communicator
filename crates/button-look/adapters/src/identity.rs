//! The app id: the bundle id of the running copy.
//!
//! A release build and a dev build have their own bundle ids, so each one
//! keeps its own data folder and finds only its own running copy.

use objc2_foundation::NSBundle;

/// The bundle id of a release build, in `apps/app/Info.plist`.
pub const RELEASE_APP_ID: &str = "com.yburlabs.agent-communicator";

/// Gives the bundle id of the running app bundle. A program with no
/// bundle, such as `cargo run` or a test, gets [`RELEASE_APP_ID`].
#[must_use]
pub fn app_id() -> String {
    NSBundle::mainBundle()
        .bundleIdentifier()
        .map_or_else(|| RELEASE_APP_ID.to_owned(), |id| id.to_string())
}

#[cfg(test)]
mod tests {
    use super::{RELEASE_APP_ID, app_id};

    #[test]
    fn a_program_with_no_bundle_gets_the_release_id() {
        assert_eq!(app_id(), RELEASE_APP_ID, "a test binary has no bundle");
    }
}
