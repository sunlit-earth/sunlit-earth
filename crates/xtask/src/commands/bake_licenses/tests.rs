use super::*;
use crate::runner::RealRunner;
use std::collections::BTreeSet;

fn package(name: &str, version: &str, license: &str) -> Package {
    Package {
        name: name.to_owned(),
        version: version.to_owned(),
        license: normalize_expression(license),
        repository: None,
    }
}

/// A fabricated `cargo metadata` answer: the two workspace members and
/// two registry crates, one of them with a legacy license spelling.
fn fabricated_metadata() -> String {
    serde_json::json!({
        "packages": [
            {"id": "app", "name": "sunlit-earth", "version": "0.1.0",
             "license": "GPL-3.0-or-later", "repository": null},
            {"id": "core", "name": "sunlit-core", "version": "0.1.0",
             "license": "GPL-3.0-or-later", "repository": null},
            {"id": "normal", "name": "shipped", "version": "1.0.0",
             "license": "MIT/Apache-2.0", "repository": "https://example.invalid/shipped"},
            {"id": "quiet", "name": "quiet", "version": "0.2.0",
             "license": null, "repository": null}
        ],
        "workspace_members": ["app", "core"]
    })
    .to_string()
}

/// The committed document, which several of these tests parse rather than
/// asking the renderer what it would have written.
fn committed_notices() -> String {
    let path = store::repo_root().join(NOTICES_PATH);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("reading {}: {e}", path.display()))
}

/// The Packages half and the License texts half of a document.
fn halves(document: &str) -> (&str, &str) {
    document
        .split_once("\n## License texts\n")
        .expect("the document has a License texts section")
}

/// Every `[label](target)` in a string, in the order they appear.
fn markdown_links(text: &str) -> Vec<(&str, &str)> {
    let mut found = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find('[') {
        rest = &rest[open + 1..];
        let Some(close) = rest.find("](") else { break };
        let label = &rest[..close];
        rest = &rest[close + 2..];
        let Some(end) = rest.find(')') else { break };
        found.push((label, &rest[..end]));
        rest = &rest[end + 1..];
    }
    found
}

/// The same string with every `[label](target)` reduced to its label, so an
/// operand that was never linked reads the same as one that was.
fn without_links(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(open) = rest.find('[') {
        out.push_str(&rest[..open]);
        rest = &rest[open + 1..];
        let Some(close) = rest.find("](") else {
            out.push('[');
            break;
        };
        out.push_str(&rest[..close]);
        rest = &rest[close + 2..];
        let Some(end) = rest.find(')') else { break };
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out
}

/// The `id` of every explicit anchor in a string.
fn anchors_in(text: &str) -> BTreeSet<&str> {
    let mut found = BTreeSet::new();
    let mut rest = text;
    while let Some(open) = rest.find("<a id=\"") {
        rest = &rest[open + 7..];
        let Some(end) = rest.find('"') else { break };
        found.insert(&rest[..end]);
        rest = &rest[end + 1..];
    }
    found
}

/// The number and identifier of every license section in a string.
fn sections_in(text: &str) -> Vec<(usize, &str)> {
    text.lines()
        .filter_map(|line| line.strip_prefix("### License "))
        .map(|heading| {
            let (number, identifier) = heading
                .split_once(": ")
                .unwrap_or_else(|| panic!("a section heading reads {heading:?}"));
            (
                number
                    .parse()
                    .unwrap_or_else(|e| panic!("{heading:?} is not numbered: {e}")),
                identifier,
            )
        })
        .collect()
}

/// The invariant the whole design rests on: every operand of every
/// package's expression is a link, and it lands on the section that carries
/// that operand's own text.
fn assert_every_operand_resolves(document: &str) -> usize {
    let (packages, texts) = halves(document);
    let anchors = anchors_in(texts);
    assert!(!anchors.is_empty(), "the document defines no anchors");
    let mut resolved = 0;
    for line in packages.lines().filter(|line| line.starts_with("- `")) {
        let fields: Vec<&str> = line.split(", ").collect();
        let expression = fields
            .get(1)
            .unwrap_or_else(|| panic!("{line:?} names no license expression"));
        let links = markdown_links(expression);
        let plain = without_links(expression);
        for identifier in identifiers(&plain) {
            let Some((_, target)) = links.iter().find(|(label, _)| *label == identifier) else {
                panic!("{line:?} does not link {identifier}");
            };
            let anchor = target.strip_prefix('#').unwrap_or_else(|| {
                panic!("{line:?} sends {identifier} to {target}, which is not in this file")
            });
            assert!(
                anchors.contains(anchor),
                "{line:?} sends {identifier} to #{anchor}, which no section defines"
            );
            let section = format!("<a id=\"{anchor}\"></a>\n\n### License ");
            let Some((_, after)) = texts.split_once(&section) else {
                panic!("#{anchor} heads no section");
            };
            let heading = after.lines().next().unwrap_or_default();
            assert!(
                heading.ends_with(&format!(": {identifier}")),
                "{line:?} sends {identifier} to the section headed {heading:?}"
            );
            resolved += 1;
        }
    }
    resolved
}

#[test]
fn the_catalog_covers_every_package_and_names_the_workspace_members() {
    let (catalog, members) = parse_catalog(&fabricated_metadata()).expect("the fabrication");
    assert_eq!(catalog.len(), 4);
    assert_eq!(
        members,
        vec![
            ("sunlit-earth".to_owned(), "0.1.0".to_owned()),
            ("sunlit-core".to_owned(), "0.1.0".to_owned())
        ]
    );
}

#[test]
fn the_catalog_normalizes_a_legacy_expression_and_tolerates_a_missing_one() {
    let (catalog, _) = parse_catalog(&fabricated_metadata()).expect("the fabrication");
    let shipped = &catalog[&("shipped".to_owned(), "1.0.0".to_owned())];
    assert_eq!(shipped.license, "MIT OR Apache-2.0");
    let quiet = &catalog[&("quiet".to_owned(), "0.2.0".to_owned())];
    assert_eq!(quiet.license, "");
}

/// `cargo tree --format {p}` decorates a line three ways: a workspace
/// member carries its path, a proc-macro says so, and a subtree printed
/// elsewhere is `(*)`. The pair is the first two words either way.
#[test]
fn a_tree_line_yields_its_name_and_version_whatever_follows_them() {
    let stdout = concat!(
        "sunlit-earth v0.1.0-beta.1 (/repo/crates/sunlit-app)\n",
        "serde_derive v1.0.228 (proc-macro)\n",
        "syn v2.0.108 (*)\n",
        "\n",
        "wgpu v28.0.0\n"
    );
    assert_eq!(
        parse_tree(stdout).expect("the fabricated tree"),
        vec![
            ("sunlit-earth".to_owned(), "0.1.0-beta.1".to_owned()),
            ("serde_derive".to_owned(), "1.0.228".to_owned()),
            ("syn".to_owned(), "2.0.108".to_owned()),
            ("wgpu".to_owned(), "28.0.0".to_owned()),
        ]
    );
}

#[test]
fn a_tree_line_with_no_version_is_an_error_rather_than_a_guess() {
    assert!(parse_tree("something-odd\n").is_err());
    assert!(parse_tree("name 1.2.3\n").is_err());
}

#[test]
fn the_legacy_slash_spellings_normalize_to_or() {
    for legacy in [
        "MIT/Apache-2.0",
        "MIT / Apache-2.0",
        "Apache-2.0 / MIT",
        "Apache-2.0/MIT",
        "BSD-3-Clause/MIT",
    ] {
        let normalized = normalize_expression(legacy);
        assert!(
            !normalized.contains('/'),
            "{legacy} normalized to {normalized}"
        );
        assert_eq!(normalized.split(" OR ").count(), 2, "{normalized}");
    }
}

#[test]
fn an_expression_yields_its_operands_and_none_of_its_operators() {
    assert_eq!(
        identifiers("(MIT OR Apache-2.0) AND Unicode-3.0"),
        ["MIT", "Apache-2.0", "Unicode-3.0"]
    );
    assert_eq!(
        identifiers("Apache-2.0 WITH LLVM-exception OR MIT"),
        ["Apache-2.0", "LLVM-exception", "MIT"]
    );
    assert_eq!(identifiers(""), [] as [&str; 0]);
}

#[test]
fn every_operand_of_an_expression_becomes_its_own_link() {
    let linked = link_expression("MIT OR Apache-2.0");
    assert_eq!(
        linked,
        "[MIT](https://spdx.org/licenses/MIT.html) OR \
         [Apache-2.0](https://spdx.org/licenses/Apache-2.0.html)"
    );
}

#[test]
fn a_conjunction_links_both_operands_rather_than_choosing() {
    let linked = link_expression("Apache-2.0 AND ISC");
    assert!(linked.contains("[Apache-2.0](https://spdx.org/licenses/Apache-2.0.html)"));
    assert!(linked.contains("[ISC](https://spdx.org/licenses/ISC.html)"));
    assert!(linked.contains(" AND "), "{linked}");
}

#[test]
fn an_exception_and_a_parenthesized_expression_keep_their_shape() {
    let with = link_expression("Apache-2.0 WITH LLVM-exception OR MIT");
    assert!(with.contains("WITH [LLVM-exception](https://spdx.org/licenses/LLVM-exception.html)"));
    let grouped = link_expression("(MIT OR Apache-2.0) AND Unicode-3.0");
    assert!(grouped.starts_with("([MIT]"), "{grouped}");
    assert!(grouped.contains(") AND [Unicode-3.0]"), "{grouped}");
}

/// The one case the derived URL gets wrong: `LicenseRef-*` is not an SPDX
/// identifier and spdx.org has no page for it, so Slint's operands go to
/// Slint's own license files and anything else gets no link at all rather
/// than a dead one.
#[test]
fn the_slint_license_refs_point_at_slints_own_files() {
    let linked = link_expression(
        "GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0",
    );
    assert!(linked.contains("[GPL-3.0-only](https://spdx.org/licenses/GPL-3.0-only.html)"));
    assert!(linked.contains(
        "[LicenseRef-Slint-Royalty-free-2.0](https://github.com/slint-ui/slint/blob/master/\
         LICENSES/LicenseRef-Slint-Royalty-free-2.0.md)"
    ));
    assert!(!linked.contains("spdx.org/licenses/LicenseRef"), "{linked}");
}

#[test]
fn an_unknown_license_ref_gets_no_link_at_all() {
    let linked = link_expression("LicenseRef-Something-Else");
    assert!(!linked.contains("http"), "{linked}");
    assert!(linked.contains(NO_SPDX_PAGE), "{linked}");
}

#[test]
fn a_manifest_with_no_license_field_says_so_instead_of_linking_nothing() {
    let linked = link_expression("");
    assert!(!linked.contains('['), "{linked}");
    assert!(linked.contains("not declared"), "{linked}");
}

#[test]
fn the_rendered_list_has_one_line_per_crate_and_no_rejected_construct() {
    let packages = vec![
        package("alpha", "1.0.0", "MIT"),
        package("beta", "2.0.0", "Apache-2.0"),
    ];
    let list = render_list(&packages);
    assert_eq!(list.matches("\n- `").count(), 2, "{list}");
    assert!(
        !list.contains("```"),
        "the tab's parser rejects code blocks"
    );
    assert!(!list.contains("\n---"), "the tab's parser rejects rules");
    assert!(!list.contains('|'), "the tab's parser rejects tables");
}

#[test]
fn a_fence_is_longer_than_any_backtick_run_inside_the_text() {
    assert_eq!(fence_for("plain\n"), "```");
    assert_eq!(fence_for("``` inside\n"), "````");
    assert_eq!(fence_for("  ````` indented\n"), "``````");
}

#[test]
fn versions_sort_by_number_rather_than_by_string() {
    let mut versions = ["0.10.1", "0.9.4", "1.0.0-rc.1", "1.0.0"];
    versions.sort_by_key(|v| version_key(v));
    assert_eq!(versions, ["0.9.4", "0.10.1", "1.0.0", "1.0.0-rc.1"]);
}

#[test]
fn both_commands_are_locked_and_the_tree_is_filtered_by_kind_and_target() {
    assert!(
        metadata_cmd("cargo", Path::new("/repo"))
            .args
            .contains(&"--locked".to_owned())
    );
    let tree = tree_cmd("cargo", Path::new("/repo"), "x86_64-pc-windows-msvc");
    assert!(
        tree.args.contains(&"--locked".to_owned()),
        "{:?}",
        tree.args
    );
    for pair in [
        ["--edges", "normal"],
        ["--target", "x86_64-pc-windows-msvc"],
        ["--package", "sunlit-earth"],
    ] {
        let pair = pair.map(str::to_owned);
        assert!(
            tree.args.windows(2).any(|window| window == pair),
            "{pair:?} is missing from {:?}",
            tree.args
        );
    }
}

/// The two expressions in this tree that an operand walk is most likely to
/// get wrong: one parenthesized, one carrying an exception through `WITH`.
/// Rendered here against the real corpus and then parsed back out of the
/// document, so a renderer that dropped the exception or swallowed a paren
/// fails even though `MIT OR Apache-2.0` would still look right.
#[test]
fn the_hard_expressions_link_every_operand_they_name() {
    let repo = store::repo_root();
    let packages = vec![
        package("grouped", "1.0.0", "(MIT OR Apache-2.0) AND Unicode-3.0"),
        package(
            "excepted",
            "2.0.0",
            "Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT",
        ),
        package(
            "slinty",
            "3.0.0",
            "GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR \
             LicenseRef-Slint-Software-3.0",
        ),
    ];
    let texts = license_texts(&repo, &packages).expect("the committed corpus");
    let document = render_notices(&packages, &texts);
    assert_eq!(assert_every_operand_resolves(&document), 10, "{document}");
    assert!(
        document.contains("- `grouped 1.0.0`, ([MIT](#license-"),
        "the parenthesis moved: {document}"
    );
    assert!(
        document.contains("WITH [LLVM-exception](#license-"),
        "the exception lost its link: {document}"
    );
}

/// The sections are ordered case-insensitively, which is the one thing
/// keeping `LLVM-exception` from filing ahead of the `LicenseRef-` texts a
/// reader looks for under L-i.
#[test]
fn the_sections_are_ordered_case_insensitively_and_numbered_from_one() {
    let repo = store::repo_root();
    let packages = vec![package(
        "mixed",
        "1.0.0",
        "MIT OR LLVM-exception OR ISC OR LicenseRef-Slint-Software-3.0",
    )];
    let texts = license_texts(&repo, &packages).expect("the committed corpus");
    let order: Vec<&str> = texts.iter().map(|text| text.identifier.as_str()).collect();
    assert_eq!(
        order,
        [
            "ISC",
            "LicenseRef-Slint-Software-3.0",
            "LLVM-exception",
            "MIT"
        ]
    );
    let document = render_notices(&packages, &texts);
    assert_eq!(
        sections_in(halves(&document).1),
        vec![
            (1, "ISC"),
            (2, "LicenseRef-Slint-Software-3.0"),
            (3, "LLVM-exception"),
            (4, "MIT")
        ]
    );
}

/// An identifier with no corpus file is the only way a license enters the
/// tree unnoticed, so the bake stops and says what to fetch, where the
/// field is, and where the file goes.
#[test]
fn an_identifier_with_no_corpus_text_names_the_url_and_the_path() {
    let repo = store::repo_root();
    let invented = package("invented", "1.0.0", "MIT AND Fictitious-1.0");
    let error = license_texts(&repo, &[invented]).expect_err("Fictitious-1.0 has no corpus file");
    for expected in [
        "Fictitious-1.0",
        "invented 1.0.0",
        "https://spdx.org/licenses/Fictitious-1.0.json",
        "licenseText",
        "licenseExceptionText",
        "assets/licenses/Fictitious-1.0.txt",
        "cargo xtask bake licenses",
    ] {
        assert!(error.contains(expected), "{expected:?} is missing: {error}");
    }
}

/// The same invariant as `the_hard_expressions_link_every_operand_they_name`
/// over the document that actually ships, which is the one whose links a
/// reader clicks.
#[test]
fn every_operand_link_in_the_committed_document_resolves() {
    let document = committed_notices();
    let resolved = assert_every_operand_resolves(&document);
    assert!(
        resolved > 500,
        "only {resolved} operands were checked, so the document is not the shipping one"
    );
}

#[test]
fn every_referenced_identifier_has_exactly_one_section() {
    let document = committed_notices();
    let (packages, texts) = halves(&document);
    let referenced: BTreeSet<&str> = packages
        .lines()
        .filter(|line| line.starts_with("- `"))
        .flat_map(markdown_links)
        .map(|(label, _)| label)
        .collect();
    let sections = sections_in(texts);
    assert_eq!(
        sections.len(),
        referenced.len(),
        "{} sections for {} identifiers",
        sections.len(),
        referenced.len()
    );
    for identifier in &referenced {
        let mine: Vec<usize> = sections
            .iter()
            .filter(|(_, named)| named == identifier)
            .map(|(number, _)| *number)
            .collect();
        assert_eq!(mine.len(), 1, "{identifier} has sections {mine:?}");
    }
    assert_eq!(
        sections
            .iter()
            .map(|(number, _)| *number)
            .collect::<Vec<_>>(),
        (1..=sections.len()).collect::<Vec<_>>()
    );
}

/// Nothing may happen to a license text between the corpus and the
/// document: no rewrapping, no trimming, no line-ending conversion.
#[test]
fn each_corpus_text_reaches_the_document_byte_for_byte() {
    let repo = store::repo_root();
    let document = committed_notices();
    let (_, texts) = halves(&document);
    let sections = sections_in(texts);
    assert!(sections.len() > 10, "{} sections", sections.len());
    for (number, identifier) in sections {
        let path = corpus_path(&repo, identifier);
        let corpus = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("reading {}: {e}", path.display()));
        assert_eq!(
            texts.matches(corpus.as_str()).count(),
            1,
            "license {number}, {identifier}, is not in the document exactly as \
             {} has it",
            path.display()
        );
    }
}

/// The walk needs `cargo metadata` and `cargo tree`, so a checkout that
/// cannot resolve the tree skips with a printed reason rather than failing.
/// The corpus is committed, so a failure to read it is not skippable.
#[test]
fn the_committed_bake_matches_a_fresh_one() {
    let repo = store::repo_root();
    let packages = match collect(&RealRunner, &repo) {
        Ok(packages) => packages,
        Err(reason) => {
            println!("skipping: the shipping tree could not be resolved: {reason}");
            return;
        }
    };
    let texts = license_texts(&repo, &packages).unwrap_or_else(|e| panic!("{e}"));
    for (relative, fresh) in [
        (LIST_PATH, render_list(&packages)),
        (NOTICES_PATH, render_notices(&packages, &texts)),
    ] {
        let path = repo.join(relative);
        let committed = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("reading {}: {e}", path.display()));
        assert!(
            committed == fresh,
            "{relative} differs from a fresh bake ({} bytes on disk, {} fresh); \
             run `cargo xtask bake licenses`",
            committed.len(),
            fresh.len()
        );
    }
}

/// The list is what the About window parses, so the crates the attribution
/// document names individually have to actually be in it, and the ones
/// that are not in the binary have to stay out.
#[test]
fn the_committed_list_names_the_shipping_crates_and_no_others() {
    let path = store::repo_root().join(LIST_PATH);
    let list = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("reading {}: {e}", path.display()));
    for present in ["slint", "wgpu", "astronomy-engine-bindings"] {
        assert!(
            list.contains(&format!("- `{present} ")),
            "{present} is missing"
        );
    }
    for absent in [
        "proptest",
        "i-slint-backend-testing",
        "slint-build",
        "embed-resource",
        "xtask",
        "sunlit-core",
        "sunlit-earth",
    ] {
        assert!(
            !list.contains(&format!("- `{absent} ")),
            "{absent} reached the committed list"
        );
    }
}
