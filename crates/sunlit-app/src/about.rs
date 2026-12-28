//! Lazily created About window and the documents it shows.
//!
//! Three documents reach the window, all of them `include_str!`'d at compile
//! time so nothing reads a path at runtime. The GPLv3 goes in as plain text,
//! because every markdown path through Slint reflows a document that is
//! already hard-wrapped at 76 columns with load-bearing indentation. The two
//! markdown files take the two paths their shapes ask for.
//!
//! `assets/ATTRIBUTION.md` is a document: headings, sections, nested bullets.
//! `StyledText` cannot lay one out, and that is a limit of the element rather
//! than of how it is used. It rejects a heading outright and has no font size
//! to give one, it stacks paragraphs with no gap and no spacing property, and
//! its list bullet is literal text glued to the paragraph, so a wrapped line
//! gets no hanging indent. So `parse_blocks` cuts the file into blocks, the
//! tab renders one element per block, and only a block's own inline markdown
//! goes through `StyledText::from_markdown`. A block is one paragraph by
//! construction, which is also why none of them can hold a construct the
//! subset rejects.
//!
//! `assets/third-party.md` goes through the same parser. Measured on the real
//! 557-entry document, the block layout builds its model in 2.3 ms and lays
//! out in 28.6 ms against 1.1 ms and 27.1 ms for one `StyledText` holding all
//! 557 paragraphs, so an element per line costs about a millisecond and a half
//! and there is no reason for the two tabs to render differently. The bake
//! writes that document without a title, since the tab label already says
//! what it is.

use std::cell::RefCell;
use std::rc::Rc;

use slint::ComponentHandle;

use crate::{AboutBlock, AboutWindow, MainWindow};

/// The credits, the source of truth for them, and what the bundle links to.
const ATTRIBUTION: &str = include_str!("../../../assets/ATTRIBUTION.md");

/// The crate list `cargo xtask bake licenses` writes.
const THIRD_PARTY: &str = include_str!("../../../assets/third-party.md");

/// The licence this program is under, read from the repository root at compile
/// time. `git archive` of `HEAD` carries `LICENSE`, so a release build gets
/// the same bytes, and rustc records the file in the dep-info, so editing it
/// rebuilds this crate.
const LICENSE: &str = include_str!("../../../LICENSE");

/// The fixed-width family the licence tab asks for.
///
/// One real family name per platform rather than the generic "monospace",
/// which Slint does not resolve: `font-family` reaches parley through
/// `FontFamilyName::named`, so a generic keyword is looked up as a family
/// nobody has and falls back to the proportional default with no error
/// anywhere. Each name below has shipped with its platform for over a decade.
/// `the_monospace_family_resolves_on_this_platform` is what keeps that true.
pub const MONO_FAMILY: &str = if cfg!(target_os = "windows") {
    "Consolas"
} else if cfg!(target_os = "macos") {
    "Menlo"
} else {
    "DejaVu Sans Mono"
};

/// Shared handle that creates the About window on first use and reuses it.
#[derive(Clone, Default)]
pub struct AboutController {
    window: Rc<RefCell<Option<AboutWindow>>>,
}

impl AboutController {
    /// Register the main window's About callback.
    pub fn register_main_window_callback(&self, main_window: &MainWindow) {
        let about = self.clone();
        main_window.on_show_about(move || {
            let _ = about.show();
        });
    }

    /// Whether the About window exists and is on screen, as a question that
    /// can be asked later and does not keep the window alive.
    pub fn visibility(&self) -> impl Fn() -> bool + 'static {
        let window = Rc::downgrade(&self.window);
        move || {
            window.upgrade().is_some_and(|slot| {
                slot.borrow()
                    .as_ref()
                    .is_some_and(|about| about.window().is_visible())
            })
        }
    }

    /// Show the existing About window, creating and populating it if needed.
    pub fn show(&self) -> Result<(), slint::PlatformError> {
        let mut slot = self.window.borrow_mut();
        if slot.is_none() {
            let window = AboutWindow::new()?;
            window.set_version(env!("CARGO_PKG_VERSION").into());
            window.set_attributions(document_model(ATTRIBUTION));
            window.set_third_party(document_model(THIRD_PARTY));
            window.set_license_text(LICENSE.into());
            window.set_mono_family(MONO_FAMILY.into());
            window.on_open_url(|url| crate::open::url(&url));
            register_escape(&window);
            window.window().on_close_requested(|| {
                crate::window_state::other_window_closed();
                slint::CloseRequestResponse::HideWindow
            });
            *slot = Some(window);
        }
        if let Some(window) = slot.as_ref() {
            window.show()?;
        }
        Ok(())
    }
}

/// Let Esc hide `window` the way its close button does.
pub fn register_escape(window: &AboutWindow) {
    let weak = window.as_weak();
    window.on_dismiss(move || {
        if let Some(window) = weak.upgrade() {
            let _ = window.hide();
            crate::window_state::other_window_closed();
        }
    });
}

/// `AboutBlock::kind` for a paragraph, the one kind that carries no depth.
const PARAGRAPH: i32 = 0;
/// `AboutBlock::kind` for a heading, whose depth is its level, 1 through 6.
const HEADING: i32 = 1;
/// `AboutBlock::kind` for a list item, whose depth is its nesting.
const LIST_ITEM: i32 = 2;

/// The deepest nesting a list item is laid out at.
///
/// Every level costs 14 px of indentation, and a document nested deeper than
/// this is not a document; without the cap a stray run of spaces would push a
/// bullet's text out of a narrow window.
const MAX_DEPTH: i32 = 4;

/// The Attributions tab's model, one row per block of a markdown document.
pub fn document_model(document: &str) -> slint::ModelRc<AboutBlock> {
    let rows: Vec<AboutBlock> = parse_blocks(document).iter().map(row).collect();
    slint::ModelRc::new(slint::VecModel::from(rows))
}

/// One block as the Slint side reads it.
///
/// A heading carries a plain string, because the tab renders it as a `Text` to
/// give it a weight and a size that `StyledText` has no property for.
fn row(block: &Block) -> AboutBlock {
    let heading = matches!(block.kind, BlockKind::Heading);
    AboutBlock {
        kind: block.kind.tag(),
        depth: block.depth,
        heading: if heading {
            block.text.as_str().into()
        } else {
            slint::SharedString::new()
        },
        body: if heading {
            slint::StyledText::default()
        } else {
            styled_or_plain(&block.text)
        },
    }
}

/// One block of a markdown document, as the Attributions tab lays it out.
#[derive(Debug, PartialEq, Eq)]
struct Block {
    kind: BlockKind,
    /// A heading's level, a list item's nesting, and zero for a paragraph.
    depth: i32,
    /// The block's inline markdown, its marker and its indentation gone.
    text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BlockKind {
    Paragraph,
    Heading,
    ListItem,
}

impl BlockKind {
    /// The number the tab's three branches compare against. The layout test in
    /// `tests/slint_ui/about.rs` drives all three, which is what keeps the two sides
    /// agreeing about them.
    const fn tag(self) -> i32 {
        match self {
            Self::Paragraph => PARAGRAPH,
            Self::Heading => HEADING,
            Self::ListItem => LIST_ITEM,
        }
    }
}

/// The blocks of a markdown document.
///
/// What it recognizes: an ATX or setext heading, a bulleted list item at any
/// nesting, and a run of anything else as one paragraph. A blank line ends a
/// block, a thematic break ends one and renders as nothing, and any other line
/// joins the open block as a soft wrap, which is what makes a wrapped bullet
/// one text rather than two. Inline markdown is never touched. An ordered list
/// is not a shape this recognizes, so it stays a paragraph and Slint's own
/// list rendering has it.
fn parse_blocks(document: &str) -> Vec<Block> {
    let lines: Vec<&str> = document.lines().collect();
    let mut blocks: Vec<Block> = Vec::new();
    let mut open: Option<Block> = None;
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index];
        index += 1;
        let trimmed = line.trim();
        if trimmed.is_empty() || is_thematic_break(trimmed) {
            blocks.extend(open.take());
            continue;
        }
        let underline = lines.get(index).map(|next| next.trim());
        if can_carry_a_setext_underline(trimmed) && underline.is_some_and(is_setext_underline) {
            blocks.extend(open.take());
            index += 1;
            blocks.push(Block {
                kind: BlockKind::Heading,
                depth: if underline.is_some_and(|next| next.starts_with('=')) {
                    1
                } else {
                    2
                },
                text: trimmed.to_owned(),
            });
            continue;
        }
        if let Some((level, text)) = atx_heading(trimmed) {
            blocks.extend(open.take());
            if !text.is_empty() {
                blocks.push(Block {
                    kind: BlockKind::Heading,
                    depth: level,
                    text: text.to_owned(),
                });
            }
            continue;
        }
        if let Some((depth, text)) = bullet_item(line) {
            blocks.extend(open.take());
            open = Some(Block {
                kind: BlockKind::ListItem,
                depth,
                text: text.to_owned(),
            });
            continue;
        }
        match open.as_mut() {
            Some(block) => {
                block.text.push(' ');
                block.text.push_str(trimmed);
            }
            None => {
                open = Some(Block {
                    kind: BlockKind::Paragraph,
                    depth: 0,
                    text: trimmed.to_owned(),
                });
            }
        }
    }
    blocks.extend(open);
    blocks
}

/// The nesting and the text of a bulleted list item, or `None` for a line that
/// opens none.
///
/// Two columns to a level, which is the least a nested item under a `- ` marker
/// can be indented by, and a tab counts as four.
fn bullet_item(line: &str) -> Option<(i32, &str)> {
    let text = line.trim_start().strip_prefix(['-', '*', '+'])?;
    if !text.is_empty() && !text.starts_with(' ') {
        return None;
    }
    let depth = i32::try_from(indent_width(line) / 2).unwrap_or(MAX_DEPTH);
    Some((depth.min(MAX_DEPTH), text.trim()))
}

/// The width of a line's leading whitespace, a tab counting as four columns.
fn indent_width(line: &str) -> usize {
    line.chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .map(|c| if c == '\t' { 4 } else { 1 })
        .sum()
}

/// Markdown, or its plain text if it will not parse.
///
/// A parse failure means the text grew a construct Slint's subset rejects, and
/// unstyled text is a better outcome than an empty tab.
fn styled_or_plain(markdown: &str) -> slint::StyledText {
    slint::StyledText::from_markdown(markdown).unwrap_or_else(|error| {
        tracing::warn!("an attribution document did not parse as markdown: {error}");
        slint::StyledText::from_plain_text(markdown)
    })
}

/// The level and the text of an ATX heading line, or `None` when the line is
/// not one.
fn atx_heading(trimmed: &str) -> Option<(i32, &str)> {
    let hashes = trimmed.chars().take_while(|c| *c == '#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let rest = &trimmed[hashes..];
    if !rest.is_empty() && !rest.starts_with(' ') {
        return None;
    }
    Some((
        i32::try_from(hashes).ok()?,
        rest.trim().trim_end_matches('#').trim(),
    ))
}

/// The text of an ATX heading line, or `None` when the line is not one.
fn heading_text(trimmed: &str) -> Option<&str> {
    atx_heading(trimmed).map(|(_, text)| text)
}

/// Whether the line is a `CommonMark` thematic break.
fn is_thematic_break(trimmed: &str) -> bool {
    let mut marker = None;
    let mut count = 0;
    for character in trimmed.chars() {
        match character {
            '-' | '_' | '*' => {
                if *marker.get_or_insert(character) != character {
                    return false;
                }
                count += 1;
            }
            ' ' | '\t' => {}
            _ => return false,
        }
    }
    count >= 3
}

/// Whether the line is a `CommonMark` setext underline.
///
/// A run of `=` or a run of `-`, of any length and nothing else. `***` and
/// `___` are thematic breaks only and never underline anything.
fn is_setext_underline(trimmed: &str) -> bool {
    !trimmed.is_empty() && (trimmed.chars().all(|c| c == '=') || trimmed.chars().all(|c| c == '-'))
}

/// Whether a setext underline below this line would make it a heading.
///
/// A paragraph line does; a blank line, another heading, a thematic break and
/// a list item do not, and for those the underline is whatever it is on its
/// own.
fn can_carry_a_setext_underline(trimmed: &str) -> bool {
    !trimmed.is_empty()
        && heading_text(trimmed).is_none()
        && !is_thematic_break(trimmed)
        && !is_setext_underline(trimmed)
        && !starts_a_list_item(trimmed)
}

/// Whether the line opens a list item, bulleted or ordered.
fn starts_a_list_item(trimmed: &str) -> bool {
    let bulleted = trimmed
        .strip_prefix(['-', '*', '+'])
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(' '));
    let ordered = {
        let digits = trimmed.chars().take_while(char::is_ascii_digit).count();
        digits > 0
            && trimmed[digits..]
                .strip_prefix(['.', ')'])
                .is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
    };
    bulleted || ordered
}

#[cfg(test)]
mod tests;
