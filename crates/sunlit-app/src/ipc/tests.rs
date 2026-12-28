use super::*;

#[test]
fn an_export_request_reads_a_path_with_spaces_and_an_optional_value() {
    use sunlit_core::config::ExportFormat;
    let request = ExportRequest::parse(r"C:\My Pictures\earth.png 640 360 png").unwrap();
    assert_eq!(request.path, r"C:\My Pictures\earth.png");
    assert_eq!((request.width, request.height), (640, 360));
    assert_eq!(request.format, ExportFormat::Png);

    let request = ExportRequest::parse("/tmp/a b/earth 1920 1080 jpeg 75").unwrap();
    assert_eq!(request.path, "/tmp/a b/earth");
    assert_eq!(request.format, ExportFormat::Jpeg);
    assert_eq!(request.value, 75);
}

#[test]
fn an_export_request_without_its_arguments_is_refused() {
    for arguments in [
        "",
        "/tmp/earth.png",
        "/tmp/earth.png 640 png",
        "640 360 png",
        "/tmp/e 640 360 gif",
        "/tmp/e 640 360 png x",
    ] {
        assert!(ExportRequest::parse(arguments).is_err(), "{arguments:?}");
    }
}

#[test]
fn a_name_something_else_holds_is_an_error_rather_than_a_panic() {
    let name = format!("sunlit-earth-ipc-test-{}", std::process::id());
    let held = bind(&name).expect("the first listener takes the name");
    let second = bind(&name);
    drop(held);
    assert!(
        second.is_err(),
        "a name already taken has to be refused, not shared"
    );
}

#[test]
fn the_windowing_line_round_trips_for_every_answer() {
    for windowing in Windowing::ALL {
        let line = format!("SIGNAL:{}", windowing.line());
        assert_eq!(Windowing::parse(&line), Some(windowing), "{line}");
    }
    assert_eq!(Windowing::parse("SIGNAL:windowing mir"), None);
    assert_eq!(Windowing::parse("SIGNAL:window_shown"), None);
}
