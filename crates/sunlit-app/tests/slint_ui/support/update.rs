//! An update to offer and the window that offers it.

use slint::ComponentHandle;

use crate::support::window::init;

const UPDATE_FEED: &[u8] =
    include_bytes!("../../../../sunlit-core/tests/fixtures/update_feed_v1.json");

/// What the reference file offers a copy of 0.5.0: 0.7.0, 0.6.1 and 0.6.0.
pub(crate) fn fixture_offer() -> sunlit_core::update::UpdateStatus {
    use sunlit_core::update::feed::{Verdict, parse};

    let feed = parse(UPDATE_FEED).expect("the reference file reads");
    match feed.verdict(&sunlit_core::update::Version::parse("0.5.0").unwrap()) {
        Verdict::Available(offer) => sunlit_core::update::UpdateStatus::Available(offer),
        Verdict::UpToDate => panic!("the reference file offers nothing to 0.5.0"),
    }
}

pub(crate) fn archive_install(os: &str, arch: &str) -> sunlit_earth::update::Install {
    sunlit_earth::update::Install::of(sunlit_earth::install::InstallKind::Archive, os, arch, false)
}

/// An update window showing `showing`, laid out so its elements can be found.
pub(crate) fn update_window(
    showing: &sunlit_earth::update::Showing,
    install: &sunlit_earth::update::Install,
) -> sunlit_earth::UpdateWindow {
    init();
    let window = sunlit_earth::UpdateWindow::new().unwrap();
    window
        .window()
        .set_size(slint::LogicalSize::new(480.0, 640.0));
    sunlit_earth::update::present(&window, showing, install);
    materialize_update(&window);
    window
}

pub(crate) fn materialize_update(window: &sunlit_earth::UpdateWindow) {
    window.show().unwrap();
    window.window().request_redraw();
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(50));
}
