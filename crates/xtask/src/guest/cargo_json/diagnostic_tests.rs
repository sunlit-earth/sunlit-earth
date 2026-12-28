use super::*;

const FAILED: &str = concat!(
    r#"{"reason":"compiler-artifact","target":{"kind":["lib"],"name":"serde"},"executable":null}"#,
    "\n",
    r#"{"reason":"compiler-message","message":{"level":"warning","rendered":"warning: unused import"}}"#,
    "\n",
    r#"{"reason":"compiler-message","message":{"level":"error","rendered":"error[E0063]: missing field `by_position`\n  --> src/lib.rs:5:9"}}"#,
    "\n",
    r#"{"reason":"compiler-message","message":{"level":"failure-note","rendered":"note: a note nobody needs"}}"#,
    "\n",
    r#"{"reason":"build-finished","success":false}"#,
);

#[test]
fn the_compilers_own_words_are_recovered_from_the_json() {
    let rendered = rendered_diagnostics(FAILED);
    assert_eq!(rendered.len(), 2, "{rendered:?}");
    assert!(rendered[0].contains("unused import"), "{rendered:?}");
    assert!(rendered[1].contains("E0063"), "{rendered:?}");
    // The whole rendering, arrows and all, rather than the message alone.
    assert!(rendered[1].contains("--> src/lib.rs:5:9"), "{rendered:?}");
}

#[test]
fn a_build_that_said_nothing_yields_nothing_rather_than_an_empty_line() {
    assert_eq!(rendered_diagnostics(""), [] as [String; 0]);
    assert_eq!(
        rendered_diagnostics(r#"{"reason":"build-finished","success":true}"#),
        [] as [String; 0]
    );
    let blank = r#"{"reason":"compiler-message","message":{"level":"error","rendered":"  "}}"#;
    assert_eq!(rendered_diagnostics(blank), [] as [String; 0]);
}

/// The artifact walk and the diagnostic walk read the same stream, and
/// neither may be confused by the other's records.
#[test]
fn artifacts_and_diagnostics_do_not_see_each_other() {
    assert_eq!(parse_artifacts(FAILED), Vec::new());
    assert_ne!(rendered_diagnostics(FAILED), [] as [String; 0]);
}
