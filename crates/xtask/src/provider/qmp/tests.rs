use super::*;
use crate::test_support::Scratch;

#[test]
fn a_request_is_one_json_line() {
    assert_eq!(request("quit"), "{\"execute\":\"quit\"}\n");
    assert!(request("system_powerdown").ends_with('\n'));
}

#[test]
fn a_request_with_arguments_is_still_one_json_line() {
    let line = request_with("screendump", &serde_json::json!({"filename": "a.png"}));
    assert_eq!(line.matches('\n').count(), 1, "the protocol is JSON lines");
    let parsed: serde_json::Value = serde_json::from_str(line.trim()).expect("must be valid JSON");
    assert_eq!(parsed["execute"], "screendump");
    assert_eq!(parsed["arguments"]["filename"], "a.png");
}

#[test]
fn a_send_key_request_names_the_key_and_holds_it() {
    let line = send_key_request("spc", 100);
    assert_eq!(line.matches('\n').count(), 1, "the protocol is JSON lines");
    let parsed: serde_json::Value =
        serde_json::from_str(line.trim()).expect("send-key must be valid JSON");
    assert_eq!(parsed["execute"], "send-key");
    assert_eq!(parsed["arguments"]["keys"][0]["type"], "qcode");
    assert_eq!(parsed["arguments"]["keys"][0]["data"], "spc");
    assert_eq!(parsed["arguments"]["hold-time"], 100);
}

#[test]
fn the_greeting_is_recognized() {
    let line = r#"{"QMP": {"version": {"qemu": {"major": 9}}, "capabilities": []}}"#;
    assert_eq!(classify(line), Ok(Reply::Greeting));
}

#[test]
fn a_result_and_an_error_are_told_apart() {
    assert_eq!(classify(r#"{"return": {}}"#), Ok(Reply::Return));
    assert_eq!(
        classify(r#"{"error": {"class": "GenericError", "desc": "no such command"}}"#),
        Ok(Reply::Error("no such command".to_owned()))
    );
    assert_eq!(
        classify(r#"{"error": {"class": "GenericError"}}"#),
        Ok(Reply::Error("unspecified QMP error".to_owned()))
    );
}

#[test]
fn events_are_not_replies() {
    assert_eq!(
        classify(r#"{"event": "SHUTDOWN", "timestamp": {"seconds": 1}}"#),
        Ok(Reply::Event("SHUTDOWN".to_owned()))
    );
}

#[test]
fn unreadable_output_is_an_error_rather_than_a_shrug() {
    assert!(classify("not json").is_err());
    assert!(classify("").is_err());
}

#[test]
fn reading_skips_events_until_a_reply_arrives() {
    let mut input = concat!(
        "{\"event\": \"RESUME\"}\n",
        "{\"event\": \"NIC_RX_FILTER_CHANGED\"}\n",
        "{\"return\": {\"status\": \"running\"}}\n"
    )
    .as_bytes();
    let value = read_until_reply(&mut input, "query-status").expect("a reply follows");
    assert_eq!(value["status"], "running");
}

#[test]
fn reading_reports_an_error_reply_with_its_description() {
    let mut input = "{\"error\": {\"desc\": \"nope\"}}\n".as_bytes();
    let err = read_until_reply(&mut input, "quit").unwrap_err();
    assert!(err.contains("nope"), "{err}");
}

#[test]
fn a_closed_socket_is_reported_as_such() {
    let mut input = "".as_bytes();
    let err = read_until_reply(&mut input, "the greeting").unwrap_err();
    assert!(err.contains("closed"), "{err}");
}

#[test]
fn an_endless_event_stream_does_not_hang_forever() {
    let flood = "{\"event\": \"RTC_CHANGE\"}\n".repeat(64);
    let mut input = flood.as_bytes();
    assert!(read_until_reply(&mut input, "quit").is_err());
}

#[test]
fn a_session_negotiates_first_and_then_answers_questions() {
    let server = fake::Server::start(&["running"]);
    let mut session = Session::connect(server.port).expect("connect to the fake monitor");
    assert_eq!(session.status().as_deref(), Ok("running"));
    assert_eq!(
        session.instruction_pointer().as_deref(),
        Some("0x00000000fffd3da2")
    );
    let dir = Scratch::new("qmp_screendump");
    let shot = dir.join("screen.png");
    assert_eq!(session.screendump(&shot), Ok(()));
    assert_eq!(session.quit(), Ok(()));

    let sent = server.received();
    assert!(
        sent.first()
            .is_some_and(|line| line.contains("qmp_capabilities")),
        "capabilities are negotiated before anything is asked: {sent:?}"
    );
    assert!(
        sent.iter().any(|line| line.contains("query-status")),
        "{sent:?}"
    );
    assert!(
        sent.iter()
            .any(|line| line.contains("screendump") && line.contains("\"png\"")),
        "the screenshot is asked for as a PNG: {sent:?}"
    );
    assert!(
        sent.iter().any(|line| line.contains("\"quit\"")),
        "{sent:?}"
    );
}

#[test]
fn a_key_is_pressed_until_the_caller_says_to_stop() {
    let server = fake::Server::start(&["running"]);
    let mut session = Session::connect(server.port).expect("connect to the fake monitor");
    let stop = || true;
    let sent = press_key_until(&mut session, "spc", 60, Duration::from_secs(30), 100, &stop)
        .expect("press once");
    // One press, and no waiting: the gap belongs between presses, not after
    // the last one, or a build would pay for a key it has stopped needing.
    assert_eq!(sent, 1);
    let lines = server.received();
    assert_eq!(
        lines
            .iter()
            .filter(|line| line.contains("send-key"))
            .count(),
        1,
        "{lines:?}"
    );
}

#[test]
fn the_instruction_pointer_comes_out_of_the_register_dump() {
    // Trimmed from a real `info registers`, which is what the monitor
    // answers with: CRLF line ends and the whole register file.
    let dump = "\r\nCPU#0\r\nRAX=0000000080000000 RBX=00000000008129c0\r\n\
                RIP=00000000fffd3da2 RFL=00000086 [--S--P-] CPL=0\r\n\
                CR0=80000033 CR2=fffffffffffffce6\r\n";
    assert_eq!(parse_rip(dump).as_deref(), Some("0x00000000fffd3da2"));
    assert_eq!(parse_rip("no registers here"), None);
}
