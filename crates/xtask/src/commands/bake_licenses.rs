//! `cargo xtask bake licenses`: the dependency tree to the two documents it
//! owes.
//!
//! Every license in the tree except the handful that ask for nothing wants its
//! text carried by whoever distributes the binary, and until this existed
//! nothing in the tree carried one. Two files come out of here.
//! `assets/third-party.md` is the compact list the About window's third tab
//! renders, one line per crate with each license identifier linked to its SPDX
//! page. `assets/THIRD-PARTY-LICENSES.md` is the document that travels in the
//! release archive: the same crates, each identifier linked to a section of
//! that same file, and the canonical text of every identifier the tree
//! references, verbatim and exactly once.
//!
//! The canonical texts come from `assets/licenses/`, a committed corpus of
//! `<identifier>.txt` files, and nothing here fetches anything. An identifier
//! the corpus has no text for fails the bake with the URL to fetch it from and
//! the path to save it at, which is the whole mechanism for adding a license.
//!
//! Both outputs are committed rather than generated during `cargo build`,
//! following `bake_icon` and `bake_stars`: a build gains no metadata walk and
//! nothing runs one on a user's machine. [`render_list`] and [`render_notices`]
//! are pure functions of a collected tree, which is what lets
//! `the_committed_bake_matches_a_fresh_one` compare the files on disk against a
//! fresh walk and fail when a dependency was added without rerunning the bake.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use crate::runner::{Cmd, Runner};
use crate::store;
use crate::util;

/// The triples this project ships, which are what the tree is resolved for.
///
/// Decision 8: one list for every platform, and it is the union over these
/// three rather than an unfiltered walk. An unfiltered walk drags in the wasm,
/// Android and Redox branches, which ship nowhere; a per-target list would
/// mean three files, three `include_str!`s and a `cfg` in the app for no gain.
/// Where a crate is in the list but not in one particular build, that is the
/// direction to err.
pub const SHIPPING_TARGETS: [&str; 3] = [
    "x86_64-pc-windows-msvc",
    "x86_64-unknown-linux-gnu",
    "aarch64-apple-darwin",
];

/// The compact list the About window renders, relative to the repository root.
pub const LIST_PATH: &str = "assets/third-party.md";

/// The document that travels in the release bundle, relative to the same root.
pub const NOTICES_PATH: &str = "assets/THIRD-PARTY-LICENSES.md";

/// What the same file is called inside the bundle, where it sits at the top
/// level next to `LICENSE`: the first place someone unpacking a release looks
/// for a notice, and no reason to make them open a directory for it.
pub const NOTICES_NAME: &str = "THIRD-PARTY-LICENSES.md";

/// The committed corpus of canonical license texts, one `<identifier>.txt` per
/// identifier, relative to the repository root.
pub const CORPUS_DIR: &str = "assets/licenses";

/// Where an unrecognized `LicenseRef-` operand sends a reader instead of a
/// link, since SPDX has no page for one.
const NO_SPDX_PAGE: &str = "no SPDX page";

/// What a package's line says in place of an expression when its manifest
/// declares none.
const UNDECLARED: &str = "license not declared in the manifest";

/// One third-party crate that reaches the binary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package {
    pub name: String,
    pub version: String,
    /// The SPDX expression from the manifest, normalized by
    /// [`normalize_expression`]. Empty when the manifest declares none, which
    /// is what a `license-file`-only package looks like.
    pub license: String,
    pub repository: Option<String>,
}

mod metadata {
    //! The subset of `cargo metadata --format-version 1` this walk reads.

    use serde::Deserialize;

    #[derive(Deserialize)]
    pub struct Metadata {
        pub packages: Vec<Package>,
        pub workspace_members: Vec<String>,
    }

    #[derive(Deserialize)]
    pub struct Package {
        pub id: String,
        pub name: String,
        pub version: String,
        pub license: Option<String>,
        pub repository: Option<String>,
    }
}

/// The command that names the crates one triple's release build links.
///
/// `cargo tree` rather than `cargo metadata --filter-platform`, which is what
/// decision 8 named. The resolve `cargo metadata` prints is feature-unified
/// across dependency kinds, so an optional dependency that only a
/// dev-dependency turns on appears in it as an ordinary normal edge: the app's
/// `i-slint-backend-testing` switches on `i-slint-backend-selector`'s feature
/// of the same name, and a normal-edge walk of that resolve therefore reaches
/// the testing backend, which no release build links. `cargo tree --edges
/// normal` resolves features per kind and does not.
///
/// `--locked` so a bake can never be the thing that updates `Cargo.lock`: the
/// committed files are a function of the committed lockfile and nothing else.
pub fn tree_cmd(cargo: &str, repo: &Path, target: &str) -> Cmd {
    Cmd::new(cargo)
        .args([
            "tree",
            "--locked",
            "--package",
            "sunlit-earth",
            "--edges",
            "normal",
            "--target",
            target,
            "--prefix",
            "none",
            "--format",
            "{p}",
        ])
        .cwd(repo)
}

/// The command that describes every package the lockfile holds.
///
/// Unfiltered, because the three trees between them name crates from all three
/// platforms and this is only the lookup table the tree walks are resolved
/// against: the license expression and the repository.
pub fn metadata_cmd(cargo: &str, repo: &Path) -> Cmd {
    Cmd::new(cargo)
        .args(["metadata", "--format-version", "1", "--locked"])
        .cwd(repo)
}

/// The name and version of every crate one `cargo tree` answer names.
///
/// A `{p}` line is `name vX.Y.Z` and then, for some crates, ` (proc-macro)`,
/// ` (*)` for a subtree printed elsewhere, or a path for a workspace member.
/// A crate name cannot contain a space, so the first two words are the pair
/// and the rest is decoration.
fn parse_tree(stdout: &str) -> Result<Vec<(String, String)>, String> {
    stdout
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(|line| {
            let (name, rest) = line
                .split_once(' ')
                .ok_or_else(|| format!("cargo tree printed {line:?}, which names no version"))?;
            let version = rest
                .split(' ')
                .next()
                .and_then(|word| word.strip_prefix('v'))
                .ok_or_else(|| format!("cargo tree printed {line:?}, which names no version"))?;
            Ok((name.to_owned(), version.to_owned()))
        })
        .collect()
}

/// The cargo to call, which is the one running this xtask when there is one.
fn cargo_program() -> String {
    util::env_var("CARGO").unwrap_or_else(|| "cargo".to_owned())
}

/// Every package the lockfile holds, keyed by name and version, and which of
/// them are this workspace's own.
///
/// A workspace member is code this repository wrote and licenses itself, so it
/// is traversed by `cargo tree` and then dropped here: `sunlit-core` is in the
/// binary, but it is not third-party.
type Catalog = (BTreeMap<(String, String), Package>, Vec<(String, String)>);

fn parse_catalog(json: &str) -> Result<Catalog, String> {
    let meta: metadata::Metadata =
        serde_json::from_str(json).map_err(|e| format!("cargo metadata did not parse: {e}"))?;
    let mut catalog = BTreeMap::new();
    let mut members = Vec::new();
    for package in &meta.packages {
        let key = (package.name.clone(), package.version.clone());
        if meta.workspace_members.contains(&package.id) {
            members.push(key.clone());
        }
        catalog.insert(
            key,
            Package {
                name: package.name.clone(),
                version: package.version.clone(),
                license: package
                    .license
                    .as_deref()
                    .map_or_default(normalize_expression),
                repository: package.repository.clone(),
            },
        );
    }
    if catalog.is_empty() {
        return Err("cargo metadata described no packages at all".to_owned());
    }
    Ok((catalog, members))
}

/// A legacy license expression in the spelling SPDX actually defines.
///
/// The tree carries four spellings of one thing (`MIT/Apache-2.0`,
/// `MIT / Apache-2.0`, `Apache-2.0/MIT`, `BSD-3-Clause/MIT`), which cargo
/// accepted before it wanted SPDX. No identifier contains a slash, so a slash
/// is always the disjunction operator.
pub fn normalize_expression(license: &str) -> String {
    license
        .replace('/', " OR ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// One piece of an SPDX expression.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Token<'a> {
    /// A license or exception identifier.
    Operand(&'a str),
    /// An operator, or one character of the punctuation and spacing between
    /// operands, carried through as it was written.
    Other(&'a str),
}

/// An expression split into its operands and everything else.
///
/// One tokenizer for the three things that read an expression: the two link
/// renderers and the walk that collects the identifiers a document needs texts
/// for. A second implementation is a second answer to "what is an operand".
fn tokens(license: &str) -> Vec<Token<'_>> {
    let identifier = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+' | '_');
    let mut out = Vec::new();
    let mut start = None;
    for (index, character) in license.char_indices() {
        if identifier(character) {
            start.get_or_insert(index);
        } else {
            if let Some(from) = start.take() {
                out.push(classify(&license[from..index]));
            }
            out.push(Token::Other(&license[index..index + character.len_utf8()]));
        }
    }
    if let Some(from) = start {
        out.push(classify(&license[from..]));
    }
    out
}

fn classify(word: &str) -> Token<'_> {
    if matches!(word.to_ascii_uppercase().as_str(), "OR" | "AND" | "WITH") {
        Token::Other(word)
    } else {
        Token::Operand(word)
    }
}

/// Every identifier an expression names, in the order it names them.
fn identifiers(license: &str) -> Vec<&str> {
    tokens(license)
        .into_iter()
        .filter_map(|token| match token {
            Token::Operand(identifier) => Some(identifier),
            Token::Other(_) => None,
        })
        .collect()
}

/// The expression with each operand rendered by `operand` and the operators,
/// parentheses and spacing left where they are.
fn render_expression(license: &str, operand: impl Fn(&str) -> String) -> String {
    if license.is_empty() {
        return UNDECLARED.to_owned();
    }
    tokens(license)
        .into_iter()
        .map(|token| match token {
            Token::Operand(identifier) => operand(identifier),
            Token::Other(text) => text.to_owned(),
        })
        .collect()
}

/// Where the canonical text of one identifier lives online, or `None` when
/// nothing derivable does.
///
/// Decision 9: one rule for every identifier rather than a table to maintain.
/// SPDX has a page per identifier by construction, so the URL is derived from
/// the identifier and a license nobody anticipated gets a working link with no
/// code change. `LicenseRef-Slint-*` is the exception the derivation gets
/// wrong: it is not an SPDX identifier and has no page, so those operands point
/// at Slint's own license files, which are named after the identifiers. Any
/// other `LicenseRef-` gets no link at all rather than a guess.
pub fn license_url(identifier: &str) -> Option<String> {
    if identifier.starts_with("LicenseRef-Slint-") {
        Some(format!(
            "https://github.com/slint-ui/slint/blob/master/LICENSES/{identifier}.md"
        ))
    } else if identifier.starts_with("LicenseRef-") {
        None
    } else {
        Some(format!("https://spdx.org/licenses/{identifier}.html"))
    }
}

/// The expression with every operand turned into a link to its SPDX page.
///
/// The operators are kept where they are, so `MIT OR Apache-2.0` reads as two
/// links joined by `OR` rather than as one link that would have to lie about
/// one of them, and `Apache-2.0 WITH LLVM-exception` links the exception too,
/// which has an SPDX page of its own.
pub fn link_expression(license: &str) -> String {
    render_expression(license, |identifier| match license_url(identifier) {
        Some(url) => format!("[{identifier}]({url})"),
        None => format!("{identifier} ({NO_SPDX_PAGE})"),
    })
}

/// The expression with every operand linked to the section of the notice
/// document that carries its text.
///
/// An operand with no section is left unlinked rather than pointed at a
/// section that does not exist, which cannot happen for a document built from
/// [`license_texts`] of the same packages and is what
/// `every_operand_link_in_the_committed_document_resolves` would catch.
fn anchor_expression(license: &str, numbers: &BTreeMap<&str, usize>) -> String {
    render_expression(license, |identifier| match numbers.get(identifier) {
        Some(number) => format!("[{identifier}](#license-{number})"),
        None => identifier.to_owned(),
    })
}

/// Sort key that orders `0.9.4` before `0.10.1`.
///
/// A string sort on versions puts a two-digit minor before a one-digit one,
/// and this list carries several crates at two majors at once, so the numeric
/// segments are compared as numbers. The trailing string keeps prereleases
/// deterministic without pretending to implement semver precedence.
fn version_key(version: &str) -> (Vec<u64>, String) {
    let numbers = version
        .split(|c: char| !c.is_ascii_digit())
        .filter(|part| !part.is_empty())
        .filter_map(|part| part.parse().ok())
        .collect();
    (numbers, version.to_owned())
}

/// Walk the three trees and union them.
pub fn collect(runner: &dyn Runner, repo: &Path) -> Result<Vec<Package>, String> {
    let cargo = cargo_program();
    let metadata = runner
        .capture(&metadata_cmd(&cargo, repo))
        .map_err(|e| format!("cannot run cargo metadata: {e}"))?;
    if !metadata.success() {
        return Err(format!("cargo metadata failed: {}", metadata.stderr.trim()));
    }
    let (catalog, members) = parse_catalog(&metadata.stdout)?;

    let mut shipping: BTreeMap<(String, String), Package> = BTreeMap::new();
    for target in SHIPPING_TARGETS {
        let output = runner
            .capture(&tree_cmd(&cargo, repo, target))
            .map_err(|e| format!("cannot run cargo tree for {target}: {e}"))?;
        if !output.success() {
            return Err(format!(
                "cargo tree for {target} failed: {}",
                output.stderr.trim()
            ));
        }
        for key in parse_tree(&output.stdout)? {
            if members.contains(&key) {
                continue;
            }
            let resolved = catalog.get(&key).ok_or_else(|| {
                format!(
                    "cargo tree named {} {} for {target}, which cargo metadata does not describe",
                    key.0, key.1
                )
            })?;
            shipping.insert(key, resolved.clone());
        }
    }
    if shipping.is_empty() {
        return Err("the shipping tree resolved to no third-party crates at all".to_owned());
    }

    let mut packages: Vec<Package> = shipping.into_values().collect();
    packages.sort_by(|a, b| {
        (a.name.to_ascii_lowercase(), version_key(&a.version))
            .cmp(&(b.name.to_ascii_lowercase(), version_key(&b.version)))
    });
    Ok(packages)
}

/// The compact list the About window's third tab renders.
///
/// Markdown that the app's own preprocessor and `StyledText::from_markdown`
/// both accept: a heading, two paragraphs and one list item per crate. No
/// table, no code block, no horizontal rule, because the parser rejects all
/// three.
pub fn render_list(packages: &[Package]) -> String {
    // No title: the About window renders this document under a tab already
    // labelled Third-party, and a heading repeating the label is noise there.
    let mut out = String::new();
    out.push_str(
        "Every crate Sunlit Earth depends on, as the union over the three platforms it \
         builds for, so a few here are absent from any one build. Each license name links \
         to its SPDX page.\n\n",
    );
    for package in packages {
        let _ = writeln!(
            out,
            "- `{} {}`: {}",
            package.name,
            package.version,
            link_expression(&package.license)
        );
    }
    out
}

/// A fence long enough that nothing inside the text can close it.
fn fence_for(text: &str) -> String {
    let longest = text
        .lines()
        .map(|line| line.trim_start().chars().take_while(|c| *c == '`').count())
        .max()
        .unwrap_or(0);
    "`".repeat(longest.max(2) + 1)
}

/// One canonical license text, as the document carries it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LicenseText {
    /// The identifier the corpus file is named after.
    pub identifier: String,
    /// The corpus file's contents, verbatim.
    pub text: String,
}

/// The canonical text of every identifier the tree references, in the order
/// the document numbers the sections.
///
/// Case-insensitive by identifier with byte order as the tiebreak, so the two
/// `LicenseRef-Slint-*` texts file with the letter a reader looks for them
/// under rather than ahead of `LLVM-exception`, which is where ASCII would put
/// them.
pub fn license_texts(repo: &Path, packages: &[Package]) -> Result<Vec<LicenseText>, String> {
    let mut referenced: BTreeMap<(String, &str), String> = BTreeMap::new();
    for package in packages {
        for identifier in identifiers(&package.license) {
            referenced
                .entry((identifier.to_ascii_lowercase(), identifier))
                .or_insert_with(|| format!("{} {}", package.name, package.version));
        }
    }
    referenced
        .into_iter()
        .map(|((_, identifier), referrer)| {
            let path = corpus_path(repo, identifier);
            let text = std::fs::read_to_string(&path)
                .map_err(|e| no_corpus_text(identifier, &referrer, &path, &e))?;
            Ok(LicenseText {
                identifier: identifier.to_owned(),
                text,
            })
        })
        .collect()
}

fn corpus_path(repo: &Path, identifier: &str) -> PathBuf {
    repo.join(CORPUS_DIR).join(format!("{identifier}.txt"))
}

/// What to do about an identifier the corpus has no text for.
///
/// This message is the whole mechanism for adding a license: a dependency that
/// introduces one fails the bake here and nowhere else, so what it prints has
/// to be everything a person needs to close the gap.
fn no_corpus_text(identifier: &str, referrer: &str, path: &Path, error: &std::io::Error) -> String {
    format!(
        "`{referrer}` is licensed under {identifier} and the corpus has no text for it: \
         cannot read {} ({error}).\n\
         Fetch https://spdx.org/licenses/{identifier}.json and save its `licenseText` field \
         verbatim, with LF line endings, as {CORPUS_DIR}/{identifier}.txt in this repository. \
         For a license exception the field is `licenseExceptionText` instead. A `LicenseRef-` \
         identifier has no SPDX page at all: take its text from the package's own copy, name \
         the file after the identifier the same way, and say in the document's preamble where \
         it came from. Then rerun `cargo xtask bake licenses`.",
        path.display()
    )
}

/// The document that travels with the binary.
///
/// The canonical text of each identifier, carried once however many crates
/// declare it, and one line per crate whose license links into it. Amendment
/// A5: a canonical text is SPDX's template, so this file carries no crate's
/// copyright holder, and its preamble says so rather than letting a reader
/// assume otherwise.
pub fn render_notices(packages: &[Package], texts: &[LicenseText]) -> String {
    let numbers: BTreeMap<&str, usize> = texts
        .iter()
        .enumerate()
        .map(|(index, text)| (text.identifier.as_str(), index + 1))
        .collect();

    let mut out = String::new();
    out.push_str("# Third-party licenses\n\n");
    let _ = write!(
        out,
        "Sunlit Earth is licensed under the GPL-3.0-or-later, whose text is in `LICENSE` beside \
         this file. This file contains the license of each of the {} third-party crates the \
         program links. Each text below is the canonical text of its identifier as SPDX \
         publishes it. `LicenseRef-Slint-Royalty-free-2.0` and `LicenseRef-Slint-Software-3.0` \
         are the two texts SPDX does not publish, having no page for either, and those are the \
         copies from Slint's own repository.\n\n",
        packages.len()
    );

    out.push_str("## Packages\n\n");
    for package in packages {
        let _ = write!(
            out,
            "- `{} {}`, {}",
            package.name,
            package.version,
            anchor_expression(&package.license, &numbers)
        );
        if let Some(repository) = &package.repository {
            let _ = write!(out, ", {repository}");
        }
        out.push('\n');
    }

    out.push_str("\n## License texts\n\n");
    for (index, text) in texts.iter().enumerate() {
        let number = index + 1;
        let _ = write!(out, "<a id=\"license-{number}\"></a>\n\n");
        let _ = write!(out, "### License {number}: {}\n\n", text.identifier);
        let fence = fence_for(&text.text);
        out.push_str(&fence);
        out.push('\n');
        out.push_str(&text.text);
        if !text.text.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(&fence);
        out.push_str("\n\n");
    }
    while out.ends_with("\n\n") {
        out.pop();
    }
    out
}

/// Write both files into the repository.
pub fn run(runner: &dyn Runner) -> Result<u8, String> {
    let repo = store::repo_root();
    let packages = collect(runner, &repo)?;
    let texts = license_texts(&repo, &packages)?;
    let list = render_list(&packages);
    let notices = render_notices(&packages, &texts);
    for (relative, contents) in [(LIST_PATH, &list), (NOTICES_PATH, &notices)] {
        let path = repo.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
        }
        std::fs::write(&path, contents)
            .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
        println!("wrote {} ({} bytes)", path.display(), contents.len());
    }
    println!(
        "{} third-party crates across {}, {} license texts",
        packages.len(),
        SHIPPING_TARGETS.join(", "),
        texts.len()
    );
    Ok(0)
}

#[cfg(test)]
mod tests;
