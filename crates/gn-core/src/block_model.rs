//! Block model + document operations — the Rust port of
//! `src/components/blockEditor/types.ts` and `src/components/blockEditor/documentModel.ts`.
//!
//! A note is a flat `Vec<Block>`; visual nesting is carried by `depth`, never by owning children.
//! That keeps serialization, selection and reordering simple, and is why every structural operation
//! here works on contiguous runs of a flat list (see [`normalize_depths`] for the invariant that
//! keeps the screen and the Markdown file agreeing).
//!
//! A block's content is an inline-HTML string (`<strong>`, `<em>`, `<a href>`, wiki-link chips…),
//! exactly like the original — [`crate::markdown`] converts it to and from Markdown. The UI parses
//! that html into styled runs for rendering.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// Deepest visual nesting the editor allows. `changeBlockDepth` clamps to it, and
/// `normalizeDepths` restores it after structural moves.
pub const MAX_BLOCK_DEPTH: usize = 6;

/// Every block kind, in the original's order.
pub const BLOCK_TYPES: [BlockType; 17] = [
    BlockType::Text,
    BlockType::Heading1,
    BlockType::Heading2,
    BlockType::Heading3,
    BlockType::Heading4,
    BlockType::Heading5,
    BlockType::Heading6,
    BlockType::Todo,
    BlockType::Bulleted,
    BlockType::Numbered,
    BlockType::Toggle,
    BlockType::Table,
    BlockType::Quote,
    BlockType::Callout,
    BlockType::Divider,
    BlockType::Code,
    BlockType::Image,
];

/// Every block colour, in the original's order.
pub const BLOCK_COLORS: [BlockColor; 19] = [
    BlockColor::Default,
    BlockColor::Gray,
    BlockColor::Brown,
    BlockColor::Orange,
    BlockColor::Yellow,
    BlockColor::Green,
    BlockColor::Blue,
    BlockColor::Purple,
    BlockColor::Pink,
    BlockColor::Red,
    BlockColor::GrayBackground,
    BlockColor::BrownBackground,
    BlockColor::OrangeBackground,
    BlockColor::YellowBackground,
    BlockColor::GreenBackground,
    BlockColor::BlueBackground,
    BlockColor::PurpleBackground,
    BlockColor::PinkBackground,
    BlockColor::RedBackground,
];

/// Pointer travel (px) before a press counts as a DRAG rather than a click. Shared so the block
/// marquee and the image resize grip agree: below it, a press that never moved must commit nothing.
pub const DRAG_SLOP: f32 = 4.0;

/// Every block kind, runtime-first for the same reason as the original: one list is the single
/// source of truth for `as_str`/`parse`, so a variant cannot be forgotten in a paste allowlist.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BlockType {
    Text,
    Heading1,
    Heading2,
    Heading3,
    Heading4,
    Heading5,
    Heading6,
    Todo,
    Bulleted,
    Numbered,
    Toggle,
    Table,
    Quote,
    Callout,
    Divider,
    Code,
    Image,
}

impl BlockType {
    pub const ALL: [BlockType; 17] = BLOCK_TYPES;

    /// The token stored on disk / in clipboard JSON.
    pub fn as_str(self) -> &'static str {
        match self {
            BlockType::Text => "text",
            BlockType::Heading1 => "heading1",
            BlockType::Heading2 => "heading2",
            BlockType::Heading3 => "heading3",
            BlockType::Heading4 => "heading4",
            BlockType::Heading5 => "heading5",
            BlockType::Heading6 => "heading6",
            BlockType::Todo => "todo",
            BlockType::Bulleted => "bulleted",
            BlockType::Numbered => "numbered",
            BlockType::Toggle => "toggle",
            BlockType::Table => "table",
            BlockType::Quote => "quote",
            BlockType::Callout => "callout",
            BlockType::Divider => "divider",
            BlockType::Code => "code",
            BlockType::Image => "image",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.as_str() == value)
    }

    /// The heading level for `heading1`..=`heading6`, else `None`.
    pub fn heading_level(self) -> Option<u8> {
        match self {
            BlockType::Heading1 => Some(1),
            BlockType::Heading2 => Some(2),
            BlockType::Heading3 => Some(3),
            BlockType::Heading4 => Some(4),
            BlockType::Heading5 => Some(5),
            BlockType::Heading6 => Some(6),
            _ => None,
        }
    }
}

impl Default for BlockType {
    fn default() -> Self {
        BlockType::Text
    }
}

/// A Notion-style block text or background colour token.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum BlockColor {
    #[default]
    Default,
    Gray,
    Brown,
    Orange,
    Yellow,
    Green,
    Blue,
    Purple,
    Pink,
    Red,
    GrayBackground,
    BrownBackground,
    OrangeBackground,
    YellowBackground,
    GreenBackground,
    BlueBackground,
    PurpleBackground,
    PinkBackground,
    RedBackground,
}

impl BlockColor {
    pub const ALL: [BlockColor; 19] = BLOCK_COLORS;

    /// The token the original's `BLOCK_COLORS` array spells (and JSON carries).
    pub fn as_str(self) -> &'static str {
        match self {
            BlockColor::Default => "default",
            BlockColor::Gray => "gray",
            BlockColor::Brown => "brown",
            BlockColor::Orange => "orange",
            BlockColor::Yellow => "yellow",
            BlockColor::Green => "green",
            BlockColor::Blue => "blue",
            BlockColor::Purple => "purple",
            BlockColor::Pink => "pink",
            BlockColor::Red => "red",
            BlockColor::GrayBackground => "gray_background",
            BlockColor::BrownBackground => "brown_background",
            BlockColor::OrangeBackground => "orange_background",
            BlockColor::YellowBackground => "yellow_background",
            BlockColor::GreenBackground => "green_background",
            BlockColor::BlueBackground => "blue_background",
            BlockColor::PurpleBackground => "purple_background",
            BlockColor::PinkBackground => "pink_background",
            BlockColor::RedBackground => "red_background",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|color| color.as_str() == value)
    }

    /// Whether this colour paints the text's background (the `bg:red` file spelling).
    pub fn is_background(self) -> bool {
        self.as_str().ends_with("_background")
    }
}

/// GFM per-column alignment.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ColumnAlign {
    Left,
    Center,
    Right,
}

impl ColumnAlign {
    pub fn as_str(self) -> &'static str {
        match self {
            ColumnAlign::Left => "left",
            ColumnAlign::Center => "center",
            ColumnAlign::Right => "right",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "left" => Some(ColumnAlign::Left),
            "center" => Some(ColumnAlign::Center),
            "right" => Some(ColumnAlign::Right),
            _ => None,
        }
    }
}

/// Media for image blocks: a root-relative `Attachments/…` ref plus its alt text.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageData {
    /// Root-relative attachment reference (`Attachments/photo.png`), or an absolute URL.
    pub src: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alt: Option<String>,
    /// Rendered width in pixels; unset means the natural/default width.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f64>,
    /// Rendered height in pixels. Never written by the editor (a drag-resize sets width and clears
    /// this, letting the aspect ratio follow), but parsed and re-serialized so a `=WxH` written by
    /// another tool survives a save untouched.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<f64>,
}

/// Structured data for simple table blocks. Cell values use the inline HTML format.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TableData {
    #[serde(default)]
    pub cells: Vec<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub header_row: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub header_column: Option<bool>,
    /// Per-column GFM alignment from the separator row (`:--`, `:-:`, `--:`); absent = default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub align: Option<Vec<Option<ColumnAlign>>>,
    /// Column widths as the source WROTE them — the column-aligned style most formatters emit.
    /// Without it every aligned table was rewritten to its compact form on the first edit, so the
    /// note failed the round-trip check and opened as raw source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub widths: Option<Vec<usize>>,
    /// Spaces either side of a cell's content, as the source wrote them: 1 for `| a | b |`, 0 for
    /// the compact `|a|b|`. Recorded alongside [`TableData::widths`] so a compact table is not
    /// rewritten to the spaced form on the first edit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pad: Option<usize>,
}

/// How a YFM container is spelled in the file: `{% note … %}` / `{% cut … %}`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum YfmKind {
    Note,
    Cut,
}

impl YfmKind {
    /// The word after `end` in the closing directive (`{% endnote %}`).
    pub fn as_str(self) -> &'static str {
        match self {
            YfmKind::Note => "note",
            YfmKind::Cut => "cut",
        }
    }
}

/// The YFM container spelling a `toggle`/`callout` block came from. The editor offers no UI for
/// these fields; they exist to be given back unchanged, which is what lets such notes round-trip.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Yfm {
    pub kind: YfmKind,
    pub quoted_title: bool,
    pub blank_before_body: usize,
    pub blank_after_body: usize,
}

/// One content block of a note.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Block {
    pub id: String,
    #[serde(rename = "type")]
    pub block_type: BlockType,
    #[serde(default)]
    pub html: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked: Option<bool>,
    /// Visual nesting level. A flat model keeps serialization and reordering simple.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depth: Option<i32>,
    /// Toggle blocks hide the contiguous, more deeply nested blocks below them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collapsed: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table: Option<TableData>,
    /// Notion-style block text or background color token.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<BlockColor>,
    /// Media for image blocks: a root-relative `Attachments/…` ref plus its alt text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<ImageData>,
    /// A fenced code block's info string — the `rust` in ```` ```rust ````. Carried so the fence
    /// round-trips: without it every highlighted snippet was rewritten to a bare ``` on the first
    /// edit, which made the note fail the round-trip check and open as raw source instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// The fence character a code block was written with, so `~~~` is not rewritten to ```` ``` ````.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fence: Option<char>,
    /// A callout's kind — the `warning` in `> [!warning]`. Carried so a note containing one can
    /// round-trip instead of being rewritten to `[!note]` on save.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub callout_kind: Option<String>,
    /// Obsidian's fold marker (`-` collapsed, `+` expanded), carried for the same reason.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub callout_fold: Option<char>,
    /// The YFM spelling this toggle/callout was read from, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub yfm: Option<Yfm>,
    /// The number an ordered list STARTED at, recorded on its first item. CommonMark takes the
    /// list's numbering from that first marker, so `5. 6. 7.` is not the same document as
    /// `1. 2. 3.`, and renumbering it from 1 rewrote the user's file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub list_start: Option<i64>,
    /// A heading's `{#id}` suffix exactly as written, leading whitespace included.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heading_anchor: Option<String>,
    /// How many blank lines stood between this block and the one above it in the source. Markdown
    /// treats one and two the same, so the serializer used to impose its own rule; recording the
    /// count lets a tight list under its heading, a loose list and a deliberate double gap all
    /// round-trip. Absent on blocks the editor itself created, which take the default spacing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blank_before: Option<usize>,
}

impl Block {
    /// The block's visual depth, defaulting to 0 like every `block.depth ?? 0` in the original.
    pub fn depth_or_zero(&self) -> i32 {
        self.depth.unwrap_or(0)
    }

    /// Whether this block's content is editable text (the original's `isEditableType`).
    pub fn is_editable(&self) -> bool {
        is_editable_type(self.block_type)
    }
}

const BASE36: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";
static COUNTER: AtomicU64 = AtomicU64::new(0);
/// 0 means "not seeded yet". Seeded from the clock on first use; no panicking unwraps anywhere.
static RNG_STATE: AtomicU64 = AtomicU64::new(0);

fn base36(mut value: u64) -> String {
    if value == 0 {
        return "0".to_string();
    }
    let mut digits = Vec::new();
    while value > 0 {
        digits.push(BASE36[(value % 36) as usize]);
        value /= 36;
    }
    digits.reverse();
    String::from_utf8(digits).unwrap_or_default()
}

fn clock_seed() -> u64 {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos() as u64)
        .unwrap_or(0x9e37_79b9_7f4a_7c15);
    let pid = std::process::id() as u64;
    nanos ^ pid.rotate_left(32) ^ 0x2545_f491_4f6c_dd1d
}

/// Mint a block id: `b<counter base36>-<six random base36 chars>`, the same shape the original's
/// `uid()` produces. The suffix is not security-sensitive — it only keeps ids from different
/// editors/sessions unique — so a tiny seeded RNG is enough.
pub fn uid() -> String {
    let counter = COUNTER.fetch_add(1, Ordering::Relaxed) + 1;
    let mut state = RNG_STATE.load(Ordering::Relaxed);
    if state == 0 {
        state = clock_seed();
    }
    let mut suffix = String::with_capacity(6);
    for _ in 0..6 {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let index = ((state >> 33) % 36) as usize;
        suffix.push(BASE36[index] as char);
    }
    RNG_STATE.store(state, Ordering::Relaxed);
    format!("b{}-{}", base36(counter), suffix)
}

/// A fresh block of `block_type` holding `html` (the original's `newBlock`).
pub fn new_block(block_type: BlockType, html: &str) -> Block {
    Block {
        id: uid(),
        block_type,
        html: html.to_string(),
        checked: None,
        depth: Some(0),
        collapsed: None,
        table: if block_type == BlockType::Table {
            Some(new_table_data(html))
        } else {
            None
        },
        color: None,
        image: None,
        language: None,
        fence: None,
        callout_kind: None,
        callout_fold: None,
        yfm: None,
        list_start: None,
        heading_anchor: None,
        blank_before: None,
    }
}

/// The 2×3 grid a brand-new table starts with.
pub fn new_table_data(first_cell: &str) -> TableData {
    TableData {
        cells: vec![
            vec![first_cell.to_string(), String::new(), String::new()],
            vec![String::new(), String::new(), String::new()],
        ],
        header_row: Some(false),
        header_column: Some(false),
        align: None,
        widths: None,
        pad: None,
    }
}

/// Block types whose content is editable text.
pub fn is_editable_type(block_type: BlockType) -> bool {
    !matches!(
        block_type,
        BlockType::Divider | BlockType::Table | BlockType::Image
    )
}

/// The widest row in a grid. A plain `Math.max(...rows)` passes one argument per row and throws on a
/// long pasted table; every table-sizing site goes through here so none can reintroduce the spread.
pub fn widest_row<R, C>(rows: &[R]) -> usize
where
    R: AsRef<[C]>,
{
    rows.iter().map(|row| row.as_ref().len()).max().unwrap_or(0)
}

// ---------------------------------------------------------------------------------------------
// documentModel.ts
// ---------------------------------------------------------------------------------------------

/// Restore-the-invariant limit shared with the original's `changeBlockDepth` default.
pub const MAX_BLOCK_DEPTH_I32: i32 = MAX_BLOCK_DEPTH as i32;

/// Every id from `anchor_id` to `focus_id` inclusive, in either direction; empty if either id is
/// missing. A `HashSet` like the original's `Set`.
pub fn block_range_ids(blocks: &[Block], anchor_id: &str, focus_id: &str) -> HashSet<String> {
    let (Some(anchor), Some(focus)) = (
        blocks.iter().position(|block| block.id == anchor_id),
        blocks.iter().position(|block| block.id == focus_id),
    ) else {
        return HashSet::new();
    };
    let (start, end) = if anchor <= focus {
        (anchor, focus)
    } else {
        (focus, anchor)
    };
    blocks[start..=end]
        .iter()
        .map(|block| block.id.clone())
        .collect()
}

/// `ids` plus every block nested under any selected block.
pub fn expand_block_ids<I, S>(blocks: &[Block], ids: I) -> HashSet<String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut expanded: HashSet<String> = ids.into_iter().map(|id| id.as_ref().to_string()).collect();
    for (index, block) in blocks.iter().enumerate() {
        if !expanded.contains(block.id.as_str()) {
            continue;
        }
        let depth = block.depth_or_zero();
        let mut child = index + 1;
        while child < blocks.len() && blocks[child].depth_or_zero() > depth {
            expanded.insert(blocks[child].id.clone());
            child += 1;
        }
    }
    expanded
}

/// The selected blocks that no other selected block contains, in document order — the roots an
/// operation that already carries descendants (indent, outdent) should be applied to.
pub fn selection_roots(blocks: &[Block], ids: &HashSet<String>) -> Vec<String> {
    let mut roots = Vec::new();
    // `i32::MAX` mirrors the original's `Infinity` sentinel.
    let mut inside_root = i32::MAX;
    for block in blocks {
        let depth = block.depth_or_zero();
        if depth <= inside_root {
            inside_root = i32::MAX;
        }
        if !ids.contains(block.id.as_str()) || depth > inside_root {
            continue;
        }
        roots.push(block.id.clone());
        inside_root = depth;
    }
    roots
}

/// One numbered item's number, counted the way [`crate::markdown::blocks_to_markdown`] writes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ListNumber {
    pub ordinal: i64,
    /// Whether the item opens its run, the one place `listStart` is read.
    pub first: bool,
}

/// Each numbered item's number, per depth. Any other block at a depth resets the run there.
pub fn list_numbers(blocks: &[Block]) -> BTreeMap<String, ListNumber> {
    let mut numbers = BTreeMap::new();
    let mut running: HashMap<i32, i64> = HashMap::new();
    for block in blocks {
        let depth = block.depth_or_zero();
        let numbered = block.block_type == BlockType::Numbered;
        running.retain(|level, _| !(*level > depth || (*level == depth && !numbered)));
        if !numbered {
            continue;
        }
        let previous = running.get(&depth).copied();
        let ordinal = match previous {
            Some(value) => value + 1,
            None => block.list_start.unwrap_or(1),
        };
        let first = previous.is_none();
        running.insert(depth, ordinal);
        numbers.insert(block.id.clone(), ListNumber { ordinal, first });
    }
    numbers
}

/// Keep a list's numbers when an edit takes away the item its `listStart` lives on: deleting or
/// retyping the `5.` of `5. 6. 7.` otherwise renumbered the rest from 1. The item that now opens
/// the run takes the number it already showed. A list counting from 1 has no number to keep.
pub fn carry_list_starts(previous: &[Block], next: Vec<Block>) -> Vec<Block> {
    let mut before: Option<BTreeMap<String, ListNumber>> = None;
    let mut after: Option<BTreeMap<String, ListNumber>> = None;
    let mut carried: HashMap<String, i64> = HashMap::new();
    for (index, head) in previous.iter().enumerate() {
        if head.block_type != BlockType::Numbered || head.list_start.unwrap_or(1) == 1 {
            continue;
        }
        // Still in place, still numbered, with the same block before it: nothing can have taken
        // its place as the run's opener. That is every keystroke typed into a list.
        let same = next.get(index);
        if let Some(same) = same {
            if same.id == head.id
                && same.block_type == BlockType::Numbered
                && same.depth == head.depth
                && (index == 0 || next.get(index - 1) == previous.get(index - 1))
            {
                continue;
            }
        }
        let before = before.get_or_insert_with(|| list_numbers(previous));
        let after = after.get_or_insert_with(|| list_numbers(&next));
        if !before.get(&head.id).is_some_and(|number| number.first)
            || after.get(&head.id).is_some_and(|number| number.first)
        {
            continue;
        }
        let depth = head.depth_or_zero();
        let successor = previous[index + 1..].iter().find(|block| {
            block.block_type == BlockType::Numbered && block.depth_or_zero() == depth
        });
        let Some(successor) = successor else {
            continue;
        };
        let Some(shown) = before.get(&successor.id) else {
            continue;
        };
        if shown.first || !after.get(&successor.id).is_some_and(|number| number.first) {
            continue;
        }
        carried.insert(successor.id.clone(), shown.ordinal);
    }
    if carried.is_empty() {
        return next;
    }
    next.into_iter()
        .map(|mut block| {
            if let Some(ordinal) = carried.get(&block.id) {
                block.list_start = Some(*ordinal);
            }
            block
        })
        .collect()
}

/// Restore the depth invariant: the first block sits at 0, and no block is more than one level
/// deeper than the one before it.
///
/// Structural operations move subtrees around VERBATIM — which keeps them from re-indenting what
/// they carry — so any of them can leave a block without the parent its depth implies. Markdown has
/// no way to write that: the writer indents from the depth alone, so the file would come back one
/// level flatter than the screen. Running this afterwards means the screen shows what the file says.
pub fn normalize_depths(blocks: &[Block]) -> Vec<Block> {
    // The ancestor chain of the block being emitted, as (depth as written → depth being written).
    // Renumbering off the chain rather than off the previous block alone is what keeps SIBLINGS
    // siblings: two list items orphaned by a delete both pop back to the same ancestor.
    let mut ancestors: Vec<(i32, i32)> = Vec::new();
    let mut changed = false;
    let mut output = Vec::with_capacity(blocks.len());
    for block in blocks {
        let raw = block.depth_or_zero();
        while ancestors
            .last()
            .is_some_and(|(ancestor_raw, _)| *ancestor_raw >= raw)
        {
            ancestors.pop();
        }
        let depth = match ancestors.last() {
            None => 0,
            Some((_, ancestor_depth)) => (*ancestor_depth + 1).min(MAX_BLOCK_DEPTH_I32),
        };
        ancestors.push((raw, depth));
        if depth == raw {
            output.push(block.clone());
        } else {
            changed = true;
            let mut next = block.clone();
            next.depth = Some(depth);
            output.push(next);
        }
    }
    if changed { output } else { blocks.to_vec() }
}

/// The result of [`duplicate_block_groups`]: the whole document and just the pasted copies.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DuplicateBlockGroups {
    pub blocks: Vec<Block>,
    pub copies: Vec<Block>,
}

/// Duplicate every selected contiguous group in place, minting fresh ids for the copies.
pub fn duplicate_block_groups<I, S, F>(
    blocks: &[Block],
    ids: I,
    mut create_id: F,
) -> DuplicateBlockGroups
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
    F: FnMut() -> String,
{
    let expanded = expand_block_ids(blocks, ids);
    let mut output = Vec::new();
    let mut copies = Vec::new();
    let mut index = 0;
    while index < blocks.len() {
        if !expanded.contains(blocks[index].id.as_str()) {
            output.push(blocks[index].clone());
            index += 1;
            continue;
        }
        let start = index;
        while index < blocks.len() && expanded.contains(blocks[index].id.as_str()) {
            index += 1;
        }
        let group = &blocks[start..index];
        let mut group_copies: Vec<Block> = group
            .iter()
            .map(|block| {
                let mut copy = block.clone();
                copy.id = create_id();
                copy
            })
            .collect();
        output.extend_from_slice(group);
        output.append(&mut group_copies.clone());
        copies.append(&mut group_copies);
    }
    DuplicateBlockGroups {
        blocks: output,
        copies,
    }
}

/// Which side of the target a dropped subtree lands on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropEdge {
    Before,
    After,
}

/// Move one or more subtrees to either side of `target_id`, landing the group's FIRST root at the
/// target's own depth — which is where the drop indicator is drawn.
///
/// Re-levelling that root is what keeps the move from disturbing anything else: a subtree that kept
/// its own depth could land between a parent and its children and adopt them, or land deeper than
/// its new neighbourhood can hold. The whole run shifts by that ONE delta, so several roots keep
/// their shape and relative positions.
pub fn move_block_subtrees<S: AsRef<str>>(
    blocks: &[Block],
    source_ids: &[S],
    target_id: &str,
    edge: DropEdge,
) -> Vec<Block> {
    let source_set: HashSet<String> = source_ids
        .iter()
        .map(|id| id.as_ref().to_string())
        .collect();
    let roots = selection_roots(blocks, &source_set);
    if roots.is_empty() || roots.iter().any(|root| root == target_id) {
        return blocks.to_vec();
    }

    let mut output: Vec<Block> = blocks.to_vec();
    let mut moved: Vec<Block> = Vec::new();
    // Read off the input, before anything moves: this is the depth the whole group is levelled by.
    let first_depth = blocks
        .iter()
        .find(|block| block.id == roots[0])
        .map(Block::depth_or_zero)
        .unwrap_or(0);
    // Back to front, so removing one group cannot shift the index of the next one to remove.
    for root in roots.iter().rev() {
        let Some(index) = output.iter().position(|block| block.id == *root) else {
            return blocks.to_vec();
        };
        let depth = output[index].depth_or_zero();
        let mut end = index + 1;
        while end < output.len() && output[end].depth_or_zero() > depth {
            end += 1;
        }
        let group: Vec<Block> = output[index..end].to_vec();
        if group.iter().any(|block| block.id == target_id) {
            return blocks.to_vec();
        }
        // `moved.unshift(...group)`: keep the roots in document order.
        let mut combined = group;
        combined.extend_from_slice(&moved);
        moved = combined;
        output.drain(index..end);
    }

    let Some(mut target_index) = output.iter().position(|block| block.id == target_id) else {
        return blocks.to_vec();
    };
    let target_depth = output[target_index].depth_or_zero();
    if edge == DropEdge::After {
        target_index += 1;
        while target_index < output.len() && output[target_index].depth_or_zero() > target_depth {
            target_index += 1;
        }
    }

    let deepest = moved.iter().map(Block::depth_or_zero).max().unwrap_or(0);
    let delta = (target_depth - first_depth).min(MAX_BLOCK_DEPTH_I32 - deepest);
    let to_insert: Vec<Block> = if delta == 0 {
        moved
    } else {
        moved
            .into_iter()
            .map(|mut block| {
                block.depth = Some(block.depth_or_zero() + delta);
                block
            })
            .collect()
    };
    output.splice(target_index..target_index, to_insert);
    output
}

/// Indent (`direction > 0`) or outdent (`direction < 0`) a block and its whole subtree.
pub fn change_block_depth(blocks: &[Block], id: &str, direction: i32) -> Vec<Block> {
    change_block_depth_with_max(blocks, id, direction, MAX_BLOCK_DEPTH_I32)
}

/// [`change_block_depth`] with an explicit depth limit (the original's optional `maxDepth`).
pub fn change_block_depth_with_max(
    blocks: &[Block],
    id: &str,
    direction: i32,
    max_depth: i32,
) -> Vec<Block> {
    let Some(index) = blocks.iter().position(|block| block.id == id) else {
        return blocks.to_vec();
    };
    let current_depth = blocks[index].depth_or_zero();
    let mut next_depth = current_depth - 1;
    if direction > 0 {
        if index == 0 {
            return blocks.to_vec();
        }
        let previous_depth = blocks[index - 1].depth_or_zero();
        next_depth = max_depth.min(current_depth + 1).min(previous_depth + 1);
    }
    if next_depth < 0 || next_depth == current_depth {
        return blocks.to_vec();
    }

    let mut end = index + 1;
    while end < blocks.len() && blocks[end].depth_or_zero() > current_depth {
        end += 1;
    }
    let delta = next_depth - current_depth;
    // Indenting is refused outright when a descendant is already at the limit: clamping it while
    // the parent still moved flattened the child into its sibling, losing a level of nesting with
    // no sign that anything had been dropped.
    if delta > 0 {
        for block in &blocks[index..end] {
            if block.depth_or_zero() + delta > max_depth {
                return blocks.to_vec();
            }
        }
    }
    blocks
        .iter()
        .enumerate()
        .map(|(block_index, block)| {
            if block_index >= index && block_index < end {
                let mut next = block.clone();
                next.depth = Some((block.depth_or_zero() + delta).max(0).min(max_depth));
                next
            } else {
                block.clone()
            }
        })
        .collect()
}

/// Write one cell of a table, leaving the source untouched (the original never mutates).
pub fn set_table_cell(table: &TableData, row: usize, column: usize, html: &str) -> TableData {
    if table
        .cells
        .get(row)
        .is_none_or(|cells| column >= cells.len())
    {
        return table.clone();
    }
    let mut next = table.clone();
    if let Some(cells) = next.cells.get_mut(row) {
        if let Some(cell) = cells.get_mut(column) {
            *cell = html.to_string();
        }
    }
    next
}

/// Append a blank row as wide as the first one.
pub fn add_table_row_data(table: &TableData) -> TableData {
    let columns = table.cells.first().map(Vec::len).unwrap_or(1);
    let mut next = table.clone();
    next.cells.push(vec![String::new(); columns]);
    next
}

/// Append a blank column, moving the positional per-column metadata with the columns.
pub fn add_table_column_data(table: &TableData) -> TableData {
    let mut next = table.clone();
    for row in &mut next.cells {
        row.push(String::new());
    }
    // Per-column metadata is positional, so it has to move with the columns — otherwise the
    // alignment and written width of every column past the edit slide onto its neighbour.
    if let Some(align) = next.align.as_mut() {
        align.push(None);
    }
    if let Some(widths) = next.widths.as_mut() {
        widths.push(0);
    }
    next
}

/// Remove a row; a table always keeps at least one.
pub fn delete_table_row_data(table: &TableData, row: usize) -> TableData {
    if table.cells.len() <= 1 || row >= table.cells.len() {
        return table.clone();
    }
    let mut next = table.clone();
    next.cells.remove(row);
    next
}

/// Remove a column and its positional metadata; a table always keeps at least one.
pub fn delete_table_column_data(table: &TableData, column: usize) -> TableData {
    let columns = table.cells.first().map(Vec::len).unwrap_or(0);
    if columns <= 1 || column >= columns {
        return table.clone();
    }
    let without = |list: &Option<Vec<usize>>| -> Option<Vec<usize>> {
        list.as_ref().map(|values| {
            values
                .iter()
                .enumerate()
                .filter(|(index, _)| *index != column)
                .map(|(_, value)| *value)
                .collect()
        })
    };
    let without_align =
        |list: &Option<Vec<Option<ColumnAlign>>>| -> Option<Vec<Option<ColumnAlign>>> {
            list.as_ref().map(|values| {
                values
                    .iter()
                    .enumerate()
                    .filter(|(index, _)| *index != column)
                    .map(|(_, value)| *value)
                    .collect()
            })
        };
    let mut next = table.clone();
    next.cells = next
        .cells
        .iter()
        .map(|row| {
            row.iter()
                .enumerate()
                .filter(|(index, _)| *index != column)
                .map(|(_, cell)| cell.clone())
                .collect()
        })
        .collect();
    next.align = without_align(&next.align);
    next.widths = without(&next.widths);
    next
}

/// Paste a spreadsheet-style grid into a table, growing it as needed and preserving untouched cells.
pub fn paste_table_grid(
    table: &TableData,
    start_row: usize,
    start_column: usize,
    matrix: &[Vec<String>],
) -> TableData {
    if matrix.is_empty() || !matrix.iter().any(|row| !row.is_empty()) {
        return table.clone();
    }
    let target_rows = table
        .cells
        .len()
        .max(start_row.saturating_add(matrix.len()));
    let widest_paste = widest_row(matrix);
    let target_columns = table
        .cells
        .first()
        .map(Vec::len)
        .unwrap_or(1)
        .max(start_column.saturating_add(widest_paste));
    let grow = |list: &Option<Vec<usize>>, fill: usize| -> Option<Vec<usize>> {
        list.as_ref().map(|values| {
            (0..target_columns)
                .map(|index| values.get(index).copied().unwrap_or(fill))
                .collect()
        })
    };
    let grow_align = |list: &Option<Vec<Option<ColumnAlign>>>| -> Option<Vec<Option<ColumnAlign>>> {
        list.as_ref().map(|values| {
            (0..target_columns)
                .map(|index| values.get(index).copied().flatten())
                .collect()
        })
    };
    let mut next = table.clone();
    next.cells = (0..target_rows)
        .map(|row_index| {
            (0..target_columns)
                .map(|column_index| {
                    let pasted = row_index
                        .checked_sub(start_row)
                        .and_then(|row| matrix.get(row))
                        .and_then(|row| {
                            column_index
                                .checked_sub(start_column)
                                .and_then(|c| row.get(c))
                        });
                    match pasted {
                        Some(cell) => cell.clone(),
                        None => table
                            .cells
                            .get(row_index)
                            .and_then(|row| row.get(column_index))
                            .cloned()
                            .unwrap_or_default(),
                    }
                })
                .collect()
        })
        .collect();
    next.align = grow_align(&next.align);
    next.widths = grow(&next.widths, 0);
    next
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(id: &str, depth: i32) -> Block {
        let mut block = new_block(BlockType::Text, id);
        block.id = id.to_string();
        block.depth = Some(depth);
        block
    }

    fn ids(blocks: &[Block]) -> Vec<String> {
        blocks.iter().map(|block| block.id.clone()).collect()
    }

    fn depth_pairs(blocks: &[Block]) -> Vec<(String, i32)> {
        blocks
            .iter()
            .map(|block| (block.id.clone(), block.depth_or_zero()))
            .collect()
    }

    /// The same small LCG the original test uses, kept in f64 so the sequence matches JavaScript's
    /// double arithmetic exactly (the product exceeds 2^53).
    struct Rng {
        state: f64,
    }

    impl Rng {
        fn new(seed: f64) -> Self {
            Self { state: seed }
        }

        fn next(&mut self, modulus: f64) -> f64 {
            self.state = (self.state * 1103515245.0 + 12345.0) % 2147483648.0;
            self.state % modulus
        }
    }

    #[test]
    fn block_type_and_color_tables_are_complete() {
        assert_eq!(BLOCK_TYPES.len(), 17);
        for (index, kind) in BLOCK_TYPES.iter().enumerate() {
            assert_eq!(BlockType::parse(kind.as_str()), Some(*kind));
            assert_eq!(BLOCK_TYPES[index], BLOCK_TYPES[index]);
        }
        assert_eq!(BLOCK_TYPES, BlockType::ALL);
        assert_eq!(BLOCK_COLORS.len(), 19);
        for color in BLOCK_COLORS {
            assert_eq!(BlockColor::parse(color.as_str()), Some(color));
        }
        assert_eq!(BlockColor::default(), BlockColor::Default);
        assert_eq!(BlockType::Heading3.heading_level(), Some(3));
        assert_eq!(BlockType::Text.heading_level(), None);
        assert!(BlockColor::RedBackground.is_background());
        assert!(!BlockColor::Red.is_background());
    }

    #[test]
    fn uid_shape_is_b_counter_suffix() {
        let id = uid();
        let rest = id.strip_prefix('b').expect("uid starts with b");
        let (counter, suffix) = rest.split_once('-').expect("uid has a dash");
        assert!(!counter.is_empty());
        assert!(
            counter
                .chars()
                .all(|ch| ch.is_ascii_digit() || ch.is_ascii_lowercase())
        );
        assert_eq!(suffix.len(), 6);
        assert!(
            suffix
                .chars()
                .all(|ch| ch.is_ascii_digit() || ch.is_ascii_lowercase())
        );
        let second = uid();
        assert_ne!(id, second);
        assert!(second.starts_with('b'));
    }

    #[test]
    fn new_block_defaults() {
        let text = new_block(BlockType::Text, "hello");
        assert_eq!(text.html, "hello");
        assert_eq!(text.depth, Some(0));
        assert!(text.table.is_none());
        let table = new_block(BlockType::Table, "first");
        let data = table.table.expect("table data");
        assert_eq!(
            data.cells,
            vec![
                vec!["first".to_string(), String::new(), String::new()],
                vec![String::new(), String::new(), String::new()],
            ]
        );
        assert_eq!(data.header_row, Some(false));
        assert_eq!(data.header_column, Some(false));
        assert!(is_editable_type(BlockType::Text));
        assert!(is_editable_type(BlockType::Toggle));
        assert!(!is_editable_type(BlockType::Divider));
        assert!(!is_editable_type(BlockType::Table));
        assert!(!is_editable_type(BlockType::Image));
        assert_eq!(widest_row(&[vec![1, 2, 3], vec![1]]), 3);
        assert_eq!(widest_row::<Vec<i32>, i32>(&[]), 0);
    }

    #[test]
    fn block_json_uses_the_original_field_names() {
        let mut item = new_block(BlockType::Heading2, "Title");
        item.heading_anchor = Some(" {#id}".to_string());
        item.color = Some(BlockColor::BlueBackground);
        let json = serde_json::to_value(&item).expect("serializes");
        assert_eq!(json["type"], "heading2");
        assert_eq!(json["headingAnchor"], " {#id}");
        assert_eq!(json["color"], "blue_background");
        assert_eq!(json["depth"], 0);
        let back: Block = serde_json::from_value(json).expect("deserializes");
        assert_eq!(back, item);
        assert_eq!(serde_json::to_value(BlockType::Image).unwrap(), "image");
        assert_eq!(serde_json::to_value(BlockColor::Gray).unwrap(), "gray");
    }

    #[test]
    fn change_block_depth_at_the_depth_limit() {
        // Refuses an indent that would flatten a child into its parent.
        let deep = [block("sib", 5), block("parent", 5), block("child", 6)];
        assert_eq!(change_block_depth(&deep, "parent", 1), deep);
    }

    #[test]
    fn normalize_depths_pulls_a_block_back_to_a_supported_depth() {
        let out = normalize_depths(&[block("c", 2), block("a", 0), block("b", 1)]);
        let depths: Vec<_> = out.iter().map(Block::depth_or_zero).collect();
        assert_eq!(depths, vec![0, 0, 1]);
    }

    #[test]
    fn normalize_depths_leaves_a_legal_document_alone() {
        let legal = [block("a", 0), block("a1", 1), block("a2", 1), block("b", 0)];
        assert_eq!(normalize_depths(&legal), legal);
    }

    #[test]
    fn normalize_depths_closes_a_gap_without_flattening_the_rest() {
        let out = normalize_depths(&[block("a", 0), block("b1", 2), block("b2", 3), block("c", 0)]);
        let depths: Vec<_> = out.iter().map(Block::depth_or_zero).collect();
        assert_eq!(depths, vec![0, 1, 2, 0]);
    }

    #[test]
    fn normalize_depths_always_leaves_a_legal_document() {
        let mut rng = Rng::new(12345.0);
        for _ in 0..20_000 {
            let length = 1 + rng.next(8.0) as usize;
            let input: Vec<Block> = (0..length)
                .map(|index| {
                    block(
                        &format!("b{index}"),
                        rng.next((MAX_BLOCK_DEPTH + 2) as f64) as i32,
                    )
                })
                .collect();
            let out = normalize_depths(&input);
            assert_eq!(out.len(), input.len());
            assert_eq!(ids(&out), ids(&input));
            let mut previous = -1i32;
            for item in &out {
                let depth = item.depth_or_zero();
                assert!(depth >= 0);
                assert!(depth <= (previous + 1).min(MAX_BLOCK_DEPTH_I32));
                previous = depth;
            }
        }
    }

    #[test]
    fn normalize_depths_promotes_orphaned_siblings_together() {
        let out = normalize_depths(&[block("childA", 1), block("childB", 1)]);
        let depths: Vec<_> = out.iter().map(Block::depth_or_zero).collect();
        assert_eq!(depths, vec![0, 0]);
    }

    fn nested() -> Vec<Block> {
        vec![
            block("a", 0),
            block("a1", 1),
            block("a2", 1),
            block("b", 0),
            block("b1", 1),
            block("c", 0),
        ]
    }

    #[test]
    fn expands_selected_parents_to_contiguous_descendants() {
        let mut got: Vec<String> = expand_block_ids(&nested(), ["a"]).into_iter().collect();
        got.sort();
        assert_eq!(got, vec!["a", "a1", "a2"]);
    }

    #[test]
    fn keeps_only_the_roots_of_a_selection() {
        let selection: HashSet<String> =
            ["a", "a1", "b1"].iter().map(|id| id.to_string()).collect();
        assert_eq!(selection_roots(&nested(), &selection), vec!["a", "b1"]);
    }

    #[test]
    fn builds_inclusive_ranges_in_either_direction() {
        let mut forward: Vec<String> = block_range_ids(&nested(), "a1", "b").into_iter().collect();
        forward.sort();
        assert_eq!(forward, vec!["a1", "a2", "b"]);
        let mut backward: Vec<String> = block_range_ids(&nested(), "b", "a1").into_iter().collect();
        backward.sort();
        assert_eq!(backward, vec!["a1", "a2", "b"]);
        assert!(block_range_ids(&nested(), "missing", "b").is_empty());
    }

    #[test]
    fn duplicates_a_subtree_as_one_contiguous_group() {
        let mut sequence = 0;
        let result = duplicate_block_groups(&nested(), ["a"], || {
            sequence += 1;
            format!("copy{sequence}")
        });
        assert_eq!(
            ids(&result.blocks),
            vec!["a", "a1", "a2", "copy1", "copy2", "copy3", "b", "b1", "c"]
        );
        let depths: Vec<_> = result.copies.iter().map(Block::depth_or_zero).collect();
        assert_eq!(depths, vec![0, 1, 1]);
        assert_eq!(
            result
                .copies
                .iter()
                .map(|b| b.html.as_str())
                .collect::<Vec<_>>(),
            vec!["a", "a1", "a2"]
        );
    }

    #[test]
    fn moves_a_parent_and_descendants_after_the_target_subtree() {
        assert_eq!(
            ids(&move_block_subtrees(
                &nested(),
                &["a"],
                "b",
                DropEdge::After
            )),
            vec!["b", "b1", "a", "a1", "a2", "c"]
        );
    }

    #[test]
    fn does_not_move_a_parent_into_its_own_subtree() {
        assert_eq!(
            move_block_subtrees(&nested(), &["a"], "a1", DropEdge::After),
            nested()
        );
    }

    #[test]
    fn lands_a_dropped_block_at_the_targets_level() {
        // `c` dropped between `a` and its children used to keep depth 0 and make a1/a2 its children.
        let out = move_block_subtrees(&nested(), &["c"], "a1", DropEdge::Before);
        assert_eq!(
            depth_pairs(&out),
            vec![
                ("a".into(), 0),
                ("c".into(), 1),
                ("a1".into(), 1),
                ("a2".into(), 1),
                ("b".into(), 0),
                ("b1".into(), 1),
            ]
        );
    }

    #[test]
    fn re_levels_a_whole_subtree_by_one_delta() {
        let out = move_block_subtrees(&nested(), &["a"], "b1", DropEdge::After);
        assert_eq!(
            depth_pairs(&out),
            vec![
                ("b".into(), 0),
                ("b1".into(), 1),
                ("a".into(), 1),
                ("a1".into(), 2),
                ("a2".into(), 2),
                ("c".into(), 0),
            ]
        );
    }

    #[test]
    fn moves_a_whole_selection_as_one_run_in_document_order() {
        let out = move_block_subtrees(&nested(), &["c", "a"], "b", DropEdge::Before);
        assert_eq!(
            depth_pairs(&out),
            vec![
                ("a".into(), 0),
                ("a1".into(), 1),
                ("a2".into(), 1),
                ("c".into(), 0),
                ("b".into(), 0),
                ("b1".into(), 1),
            ]
        );
    }

    #[test]
    fn refuses_a_selection_dropped_into_its_own_subtree() {
        assert_eq!(
            move_block_subtrees(&nested(), &["a", "c"], "a1", DropEdge::After),
            nested()
        );
    }

    #[test]
    fn carries_a_selection_to_the_targets_level_without_flattening() {
        let out = move_block_subtrees(&nested(), &["a", "c"], "b1", DropEdge::After);
        assert_eq!(
            depth_pairs(&out),
            vec![
                ("b".into(), 0),
                ("b1".into(), 1),
                ("a".into(), 1),
                ("a1".into(), 2),
                ("a2".into(), 2),
                ("c".into(), 1),
            ]
        );
    }

    #[test]
    fn stops_re_leveling_at_the_depth_limit() {
        let mut deep: Vec<Block> = (0..5)
            .map(|depth| block(&format!("p{depth}"), depth))
            .collect();
        deep.extend([
            block("target", 5),
            block("src", 0),
            block("child", 1),
            block("grandchild", 2),
        ]);
        let out = move_block_subtrees(&deep, &["src"], "target", DropEdge::After);
        assert_eq!(
            depth_pairs(&out[out.len() - 3..]),
            vec![
                ("src".into(), 4),
                ("child".into(), 5),
                ("grandchild".into(), 6),
            ]
        );
    }

    #[test]
    fn indents_and_outdents_a_block_with_all_descendants() {
        let indented = change_block_depth(&nested(), "b", 1);
        assert_eq!(
            indented
                .iter()
                .find(|b| b.id == "b")
                .map(Block::depth_or_zero),
            Some(1)
        );
        assert_eq!(
            indented
                .iter()
                .find(|b| b.id == "b1")
                .map(Block::depth_or_zero),
            Some(2)
        );
        let restored = change_block_depth(&indented, "b", -1);
        assert_eq!(
            restored
                .iter()
                .find(|b| b.id == "b")
                .map(Block::depth_or_zero),
            Some(0)
        );
        assert_eq!(
            restored
                .iter()
                .find(|b| b.id == "b1")
                .map(Block::depth_or_zero),
            Some(1)
        );
    }

    #[test]
    fn list_numbers_count_per_depth_and_reset_on_interruption() {
        let blocks = vec![
            block("a", 0),
            numbered("b", 0),
            numbered("c", 1),
            numbered("d", 1),
            numbered("e", 0),
            block("f", 0),
            numbered("g", 0),
        ];
        let numbers = list_numbers(&blocks);
        assert!(!numbers.contains_key("a"));
        assert_eq!(
            numbers["c"],
            ListNumber {
                ordinal: 1,
                first: true
            }
        );
        assert_eq!(
            numbers["d"],
            ListNumber {
                ordinal: 2,
                first: false
            }
        );
        assert_eq!(
            numbers["e"],
            ListNumber {
                ordinal: 2,
                first: false
            }
        );
        assert_eq!(
            numbers["g"],
            ListNumber {
                ordinal: 1,
                first: true
            }
        );
    }

    #[test]
    fn carries_a_list_start_when_its_opener_disappears() {
        // `5. 6. 7.` with the `5.` retyped into a paragraph: the 6 keeps its number.
        let previous = vec![
            text("p", 0),
            numbered_start("n5", 0, 5),
            numbered("n6", 0),
            numbered("n7", 0),
        ];
        let next = vec![
            text("p", 0),
            text("n5", 0),
            numbered("n6", 0),
            numbered("n7", 0),
        ];
        let carried = carry_list_starts(&previous, next);
        assert_eq!(carried[2].list_start, Some(6));
        // A run counting from 1 has no number to keep, and a still-in-place opener is untouched.
        let plain = vec![numbered("a", 0), numbered("b", 0)];
        assert_eq!(carry_list_starts(&plain, plain.clone()), plain);
    }

    fn text(id: &str, depth: i32) -> Block {
        block(id, depth)
    }

    fn numbered(id: &str, depth: i32) -> Block {
        let mut block = new_block(BlockType::Numbered, id);
        block.id = id.to_string();
        block.depth = Some(depth);
        block
    }

    fn numbered_start(id: &str, depth: i32, start: i64) -> Block {
        let mut block = numbered(id, depth);
        block.list_start = Some(start);
        block
    }

    fn table() -> TableData {
        TableData {
            cells: vec![vec!["a".into(), "b".into()], vec!["c".into(), "d".into()]],
            ..TableData::default()
        }
    }

    #[test]
    fn updates_a_cell_without_mutating_the_source() {
        let source = table();
        let next = set_table_cell(&source, 1, 0, "<strong>x</strong>");
        assert_eq!(next.cells[1][0], "<strong>x</strong>");
        assert_eq!(source.cells[1][0], "c");
        assert_eq!(set_table_cell(&source, 5, 0, "x"), source);
        assert_eq!(set_table_cell(&source, 0, 5, "x"), source);
    }

    #[test]
    fn adds_and_removes_rectangular_rows_and_columns() {
        let with_row = add_table_row_data(&table());
        assert_eq!(
            with_row.cells,
            vec![
                vec!["a".to_string(), "b".to_string()],
                vec!["c".to_string(), "d".to_string()],
                vec![String::new(), String::new()],
            ]
        );
        let with_column = add_table_column_data(&with_row);
        assert!(with_column.cells.iter().all(|row| row.len() == 3));
        assert_eq!(delete_table_row_data(&with_column, 1).cells.len(), 2);
        assert!(
            delete_table_column_data(&with_column, 1)
                .cells
                .iter()
                .all(|row| row.len() == 2)
        );
    }

    #[test]
    fn expands_a_table_for_spreadsheet_paste_while_preserving_untouched_cells() {
        let next = paste_table_grid(
            &table(),
            1,
            1,
            &[vec!["x".into(), "y".into()], vec!["z".into(), "w".into()]],
        );
        assert_eq!(
            next.cells,
            vec![
                vec!["a".to_string(), "b".to_string(), String::new()],
                vec!["c".to_string(), "x".to_string(), "y".to_string()],
                vec![String::new(), "z".to_string(), "w".to_string()],
            ]
        );
        assert_eq!(paste_table_grid(&table(), 0, 0, &[]), table());
        assert_eq!(paste_table_grid(&table(), 0, 0, &[vec![]]), table());
    }

    #[test]
    fn moves_per_column_metadata_with_the_columns() {
        let aligned = TableData {
            cells: vec![
                vec!["a".into(), "b".into(), "c".into()],
                vec!["1".into(), "2".into(), "3".into()],
            ],
            align: Some(vec![None, None, Some(ColumnAlign::Right)]),
            widths: Some(vec![5, 6, 7]),
            ..TableData::default()
        };
        let deleted = delete_table_column_data(&aligned, 0);
        assert_eq!(deleted.align, Some(vec![None, Some(ColumnAlign::Right)]));
        assert_eq!(deleted.widths, Some(vec![6, 7]));
        let added = add_table_column_data(&aligned);
        assert_eq!(
            added.align,
            Some(vec![None, None, Some(ColumnAlign::Right), None])
        );
        assert_eq!(added.widths, Some(vec![5, 6, 7, 0]));
        let pasted = paste_table_grid(&aligned, 0, 2, &[vec!["x".into(), "y".into()]]);
        assert_eq!(
            pasted.align,
            Some(vec![None, None, Some(ColumnAlign::Right), None])
        );
        assert_eq!(pasted.widths, Some(vec![5, 6, 7, 0]));
    }

    #[test]
    fn keeps_at_least_one_row_and_one_column() {
        let single = TableData {
            cells: vec![vec!["only".into()]],
            ..TableData::default()
        };
        assert_eq!(delete_table_row_data(&single, 0), single);
        assert_eq!(delete_table_column_data(&single, 0), single);
        assert_eq!(delete_table_row_data(&single, 99), single);
        assert_eq!(delete_table_column_data(&single, 99), single);
    }
}
