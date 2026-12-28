use slint::Model as _;

use super::*;

/// Install the testing backend for this thread, once.
///
/// `set_platform` panics on a second call, and the platform is
/// thread-local, so the flag is too. `tests/slint_ui.rs` guards its own
/// windows the same way; the two targets are separate processes.
fn init() {
    thread_local! {
        static INITIALIZED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    INITIALIZED.with(|flag| {
        if !flag.replace(true) {
            i_slint_backend_testing::init_no_event_loop();
        }
    });
}

/// Every document the window renders through the markdown parser, and the
/// tab it lands in.
const RENDERED: [(&str, &str); 2] = [
    ("assets/ATTRIBUTION.md", ATTRIBUTION),
    ("assets/third-party.md", THIRD_PARTY),
];

/// What stops a future edit from silently blanking either markdown tab.
/// Neither document meets the parser whole any more: every block of it has
/// to parse on its own, and a heading is the one block the parser never
/// sees, since a tab draws it as a plain `Text`.
#[test]
fn every_block_of_both_documents_parses_as_markdown() {
    for (name, document) in RENDERED {
        let blocks = parse_blocks(document);
        assert!(
            blocks.iter().any(|block| block.kind == BlockKind::ListItem),
            "no list item came out of {name}"
        );
        for block in blocks
            .iter()
            .filter(|block| block.kind != BlockKind::Heading)
        {
            if let Err(error) = slint::StyledText::from_markdown(&block.text) {
                panic!(
                    "a block of {name} does not parse: {error}\n{:?}",
                    block.text
                );
            }
        }
    }
}

/// The attributions carry the section headings the block layout exists to
/// size; the crate list carries none, since its own title was dropped from
/// the bake once the tab label said the same thing.
#[test]
fn only_the_attributions_document_carries_headings() {
    assert!(
        parse_blocks(ATTRIBUTION)
            .iter()
            .any(|block| block.kind == BlockKind::Heading),
        "no heading came out of the attributions document"
    );
    assert!(
        !parse_blocks(THIRD_PARTY)
            .iter()
            .any(|block| block.kind == BlockKind::Heading),
        "the crate list grew a heading, which the bake is supposed to omit"
    );
}

/// One row per block shape, since the parser is the whole of what turns a
/// markdown file into the tab's layout.
#[test]
fn the_parser_cuts_a_document_into_the_shapes_the_tab_renders() {
    use BlockKind::{Heading, ListItem, Paragraph};

    /// One block as the table below names it.
    type Shape<'a> = (BlockKind, i32, &'a str);

    let cases: &[(&str, &[Shape])] = &[
        ("# Attributions", &[(Heading, 1, "Attributions")]),
        ("## Imagery ##", &[(Heading, 2, "Imagery")]),
        ("###### Six", &[(Heading, 6, "Six")]),
        ("####### Seven", &[(Paragraph, 0, "####### Seven")]),
        ("#NoSpace", &[(Paragraph, 0, "#NoSpace")]),
        ("- item", &[(ListItem, 0, "item")]),
        (
            "* star\n+ plus",
            &[(ListItem, 0, "star"), (ListItem, 0, "plus")],
        ),
        (
            "- top\n  - nested",
            &[(ListItem, 0, "top"), (ListItem, 1, "nested")],
        ),
        // A wrapped bullet is one text, or the second line would lose the
        // hanging indent the bullet column exists for.
        ("- item\n  wrapped on", &[(ListItem, 0, "item wrapped on")]),
        ("- item\nlazily on", &[(ListItem, 0, "item lazily on")]),
        ("\t- tabbed", &[(ListItem, 2, "tabbed")]),
        // Five levels of indentation, capped at four.
        ("          - far in", &[(ListItem, 4, "far in")]),
        (
            "one\ntwo\n\nthree",
            &[(Paragraph, 0, "one two"), (Paragraph, 0, "three")],
        ),
        (
            "# Head\nbody",
            &[(Heading, 1, "Head"), (Paragraph, 0, "body")],
        ),
        (
            "- item\n\n- another",
            &[(ListItem, 0, "item"), (ListItem, 0, "another")],
        ),
        ("a\n\n---\n\nb", &[(Paragraph, 0, "a"), (Paragraph, 0, "b")]),
        ("Clouds\n---", &[(Heading, 2, "Clouds")]),
        ("Clouds\n===", &[(Heading, 1, "Clouds")]),
        ("", &[]),
        (
            "- [a](https://example.invalid) and *this*",
            &[(ListItem, 0, "[a](https://example.invalid) and *this*")],
        ),
    ];

    for (document, expected) in cases {
        let blocks = parse_blocks(document);
        let shapes: Vec<Shape> = blocks
            .iter()
            .map(|block| (block.kind, block.depth, block.text.as_str()))
            .collect();
        assert_eq!(shapes, *expected, "{document:?}");
        for block in blocks
            .iter()
            .filter(|block| block.kind != BlockKind::Heading)
        {
            assert!(
                slint::StyledText::from_markdown(&block.text).is_ok(),
                "{document:?} made a block that does not parse: {:?}",
                block.text
            );
        }
    }
}

/// A heading's text reaches the tab as a plain string and everything else
/// as parsed markdown, which is the model's half of the layout.
#[test]
fn a_heading_row_carries_a_string_and_every_other_row_carries_markdown() {
    let model = document_model("# Imagery\n\nbody\n\n- item\n");
    let rows: Vec<AboutBlock> = model.iter().collect();

    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0].kind, HEADING);
    assert_eq!(rows[0].depth, 1);
    assert_eq!(rows[0].heading, "Imagery");
    assert_eq!(rows[0].body, slint::StyledText::default());

    assert_eq!(rows[1].kind, PARAGRAPH);
    assert_eq!(rows[2].kind, LIST_ITEM);
    for row in &rows[1..] {
        assert!(row.heading.is_empty(), "{row:?} carries a heading string");
        assert_ne!(row.body, slint::StyledText::default());
    }
}

/// The license tab shows the repository's `LICENSE`, which is what proves
/// the `include_str!` path rather than a copy that drifted.
#[test]
fn the_license_tab_is_the_repositorys_license_file() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("LICENSE");
    let on_disk = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("reading {}: {e}", path.display()));
    assert_eq!(LICENSE, on_disk);
}

/// One of the two content assertions left on this document, because they
/// are the two where the wording is not ours: EUMETSAT's data licensing
/// requires this sentence and does not leave the phrasing to us, so
/// asserting it pins a requirement rather than a way of writing. Every
/// other credit was pinned by phrase and rewriting the document broke
/// those tests without changing what it credited, which is what makes
/// them overfitting.
#[test]
fn the_cloud_credit_carries_the_eumetsat_notice_verbatim() {
    assert!(
        ATTRIBUTION.contains("Contains modified EUMETSAT data"),
        "the mandatory EUMETSAT notice is missing"
    );
}

/// The other: the OSI SAF product user manual gives the credit for a
/// modification of its sea ice record the form "Contains modified
/// EUMETSAT OSI SAF", and the day faces carry the ice.
#[test]
fn the_sea_ice_credit_carries_the_osi_saf_notice_verbatim() {
    assert!(
        ATTRIBUTION.contains("Contains modified EUMETSAT OSI SAF"),
        "the mandatory OSI SAF notice is missing"
    );
}

/// Every URL the two markdown documents carry has to survive the check, or
/// a link in the window would log a refusal instead of opening.
#[test]
fn every_link_in_the_shipped_documents_is_one_the_opener_accepts() {
    for (name, document) in RENDERED {
        for link in links_in(document) {
            assert!(
                crate::open::is_web_url(&link),
                "{name} carries {link}, which the opener refuses"
            );
        }
    }
}

/// The `(url)` half of every `[text](url)` in a document.
fn links_in(document: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut rest = document;
    while let Some(start) = rest.find("](") {
        rest = &rest[start + 2..];
        if let Some(end) = rest.find(')') {
            found.push(rest[..end].to_owned());
            rest = &rest[end..];
        }
    }
    found
}

#[test]
fn main_window_callback_shows_the_version_and_all_three_documents() {
    init();
    let main_window = MainWindow::new().expect("main window");
    let controller = AboutController::default();
    controller.register_main_window_callback(&main_window);

    main_window.invoke_show_about();

    let slot = controller.window.borrow();
    let about = slot.as_ref().expect("About window was created");
    assert!(about.window().is_visible());
    assert_eq!(about.get_version(), env!("CARGO_PKG_VERSION"));
    assert_eq!(about.get_license_text(), LICENSE);
    assert!(
        about.get_attributions().row_count() > 10,
        "the attributions tab got no document"
    );
    assert!(
        about.get_third_party().row_count() > 10,
        "the third-party tab got no document"
    );
}
