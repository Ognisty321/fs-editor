//! ASS/SSA document: lossless parser and writer.
//!
//! Every piece of the source text is kept: lines outside known structures are
//! stored verbatim, and every parsed entry remembers the line it came from.
//! When writing, an entry whose parsed value still equals its original line is
//! emitted verbatim; a modified entry is re-serialised field by field, reusing
//! the original spelling of every field whose value did not change.

use std::borrow::Cow;
use std::sync::Arc;

use crate::model::{
    AssVersion, Event, EventField, EventKind, Style, StyleField, split_fields, split_key,
};
use crate::text::{LineEnding, RawLine, dominant_ending, split_lines};

/// Stable identifier of an event within a document (survives reordering and
/// undo/redo; not saved to disk).
pub type EventId = u64;

// ---------------------------------------------------------------------------
// Entries
// ---------------------------------------------------------------------------

/// A `Key: value` line of `[Script Info]` / `[Aegisub Project Garbage]`.
#[derive(Debug, Clone, PartialEq)]
pub struct InfoEntry {
    /// Comments/blank/unparseable lines preceding this entry.
    pub leading: Vec<RawLine>,
    pub key: String,
    pub value: String,
    pub orig: Option<Box<str>>,
    pub ending: LineEnding,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StyleEntry {
    pub leading: Vec<RawLine>,
    pub style: Style,
    pub orig: Option<Box<str>>,
    pub ending: LineEnding,
}

// Eq lets `Arc<EventEntry>` compare by pointer first (std specialisation)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventEntry {
    pub id: EventId,
    pub leading: Vec<RawLine>,
    pub event: Event,
    /// Shared, not copied, when an edit copies the entry: the undo history keeps both.
    pub orig: Option<Arc<str>>,
    /// The fields `orig` is in when a later `Format:` line gave others than the section's own.
    pub format: Option<Arc<Vec<EventField>>>,
    pub ending: LineEnding,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FormatLine<F> {
    pub fields: Vec<F>,
    pub orig: Option<Box<str>>,
    pub ending: LineEnding,
}

// ---------------------------------------------------------------------------
// Sections
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct InfoSection {
    pub entries: Vec<InfoEntry>,
    pub trailing: Vec<RawLine>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StyleSection {
    pub version: AssVersion,
    /// Lines between the header and the `Format:` line.
    pub pre_format: Vec<RawLine>,
    pub format: Option<FormatLine<StyleField>>,
    pub entries: Vec<Arc<StyleEntry>>,
    pub trailing: Vec<RawLine>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EventSection {
    pub pre_format: Vec<RawLine>,
    pub format: Option<FormatLine<EventField>>,
    pub entries: Vec<Arc<EventEntry>>,
    pub trailing: Vec<RawLine>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SectionBody {
    /// `[Script Info]`, `[Aegisub Project Garbage]`.
    Info(InfoSection),
    Styles(StyleSection),
    Events(EventSection),
    /// `[Fonts]`, `[Graphics]`, `[Aegisub Extradata]`, unknown or duplicate sections.
    Raw(Vec<RawLine>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SectionKind {
    ScriptInfo,
    ProjectGarbage,
    Styles,
    Events,
    Fonts,
    Graphics,
    Extradata,
    Other,
}

impl SectionKind {
    pub fn from_header(h: &str) -> (SectionKind, Option<AssVersion>) {
        let n = h
            .trim()
            .trim_start_matches('[')
            .trim_end_matches(']')
            .trim()
            .to_ascii_lowercase();
        match n.as_str() {
            "script info" => (SectionKind::ScriptInfo, None),
            "aegisub project garbage" => (SectionKind::ProjectGarbage, None),
            "v4+ styles" => (SectionKind::Styles, Some(AssVersion::Ass)),
            "v4 styles" => (SectionKind::Styles, Some(AssVersion::Ssa)),
            "v4++ styles" => (SectionKind::Styles, Some(AssVersion::AssPlusPlus)),
            "events" => (SectionKind::Events, None),
            "fonts" => (SectionKind::Fonts, None),
            "graphics" => (SectionKind::Graphics, None),
            "aegisub extradata" => (SectionKind::Extradata, None),
            _ => (SectionKind::Other, None),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Section {
    pub kind: SectionKind,
    pub header: RawLine,
    pub body: SectionBody,
}

// ---------------------------------------------------------------------------
// Document
// ---------------------------------------------------------------------------

/// A line of a script that did not read as it should.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseWarning {
    /// 1-based line number.
    pub line: usize,
    pub problem: Problem,
}

/// What is wrong with a line. All but the short ones are kept in the file as they are and are
/// not among its styles or events.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    /// The header of a section there is one of already, which is the one used.
    SecondSection(String),
    /// Not a `Key: value` line, in the styles or the events.
    NoKey { styles: bool },
    /// A line of a kind the styles or the events do not have, such as a misspelt `Dialogue`.
    UnknownKey { key: String, styles: bool },
    /// Fewer fields than Format: a style or an event with the rest empty.
    Short { styles: bool },
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let section = |styles: &bool| if *styles { "styles" } else { "events" };
        match self {
            Problem::SecondSection(header) => write!(f, "duplicate section {header} kept verbatim"),
            Problem::NoKey { styles } => {
                write!(f, "unparseable line in {} section", section(styles))
            }
            Problem::UnknownKey { key, styles } => {
                write!(
                    f,
                    "unknown line type '{key}' in {} section",
                    section(styles)
                )
            }
            Problem::Short { styles } => {
                let what = if *styles { "style" } else { "event" };
                write!(f, "{what} line has fewer fields than Format")
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct Document {
    /// Whether the source started with a byte-order mark.
    pub bom: bool,
    /// Lines before the first section header.
    pub preamble: Vec<RawLine>,
    pub sections: Vec<Arc<Section>>,
    /// Line ending used for newly created lines.
    pub default_ending: LineEnding,
    next_id: EventId,
}

// Sections are compared by pointer first: an edit copies only the sections it
// touches, so "did this edit change anything" skips the untouched ones.
impl PartialEq for Document {
    fn eq(&self, o: &Self) -> bool {
        self.bom == o.bom
            && self.preamble == o.preamble
            && self.default_ending == o.default_ending
            && self.next_id == o.next_id
            && self.sections.len() == o.sections.len()
            && (self.sections.iter())
                .zip(&o.sections)
                .all(|(a, b)| Arc::ptr_eq(a, b) || a == b)
    }
}

impl Default for Document {
    fn default() -> Self {
        Document::new()
    }
}

impl Document {
    /// An empty document with the standard three sections, like Aegisub's
    /// "New subtitles".
    pub fn new() -> Self {
        Document::with_ending(LineEnding::default_for_new())
    }

    /// [`Document::new`] with lines that end as `le`: for the lines of a file in another format,
    /// which keeps its line ending when it is saved or converted.
    pub fn with_ending(le: LineEnding) -> Self {
        let mut doc = Document {
            bom: true,
            preamble: Vec::new(),
            sections: Vec::new(),
            default_ending: le,
            next_id: 1,
        };
        doc.sections.push(Arc::new(Section {
            kind: SectionKind::ScriptInfo,
            header: RawLine::new("[Script Info]", le),
            body: SectionBody::Info(InfoSection {
                entries: Vec::new(),
                trailing: Vec::new(),
            }),
        }));
        doc.set_info("ScriptType", "v4.00+");
        doc.set_info("WrapStyle", "0");
        doc.set_info("ScaledBorderAndShadow", "yes");
        doc.set_info("YCbCr Matrix", "None");
        doc.set_info("PlayResX", "1920");
        doc.set_info("PlayResY", "1080");
        doc.ensure_styles();
        doc.ensure_events();
        doc.add_style(Style::default());
        doc.push_event(Event::dialogue(
            crate::time::Time(0),
            crate::time::Time(5000),
            "Default",
            "",
        ));
        doc
    }

    /// An empty document with no sections at all.
    pub fn empty() -> Self {
        Document {
            bom: false,
            preamble: Vec::new(),
            sections: Vec::new(),
            default_ending: LineEnding::default_for_new(),
            next_id: 1,
        }
    }

    pub fn alloc_id(&mut self) -> EventId {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    // ---- parsing -------------------------------------------------------

    pub fn parse(src: &str) -> Document {
        Self::parse_with_warnings(src).0
    }

    pub fn parse_with_warnings(src: &str) -> (Document, Vec<ParseWarning>) {
        Parser::default().run(src)
    }

    // ---- writing -------------------------------------------------------

    /// About the bytes [`Document::to_ass_string`] writes, for its buffer: one that starts
    /// small is outgrown a dozen times by a heavily typeset script, and copied each time.
    fn written_len_hint(&self) -> usize {
        let raws = |ls: &[RawLine]| ls.iter().map(|l| l.text.len() + 2).sum::<usize>();
        let sections = self.sections.iter().map(|s| match &s.body {
            SectionBody::Raw(l) => raws(l),
            SectionBody::Info(sec) => 64 * sec.entries.len(),
            SectionBody::Styles(sec) => 256 * sec.entries.len(),
            SectionBody::Events(sec) => (sec.entries.iter())
                .map(|e| {
                    let line = e.orig.as_ref().map_or(e.event.text.len() + 96, |o| o.len());
                    line + 2 + raws(&e.leading)
                })
                .sum(),
        });
        4096 + raws(&self.preamble) + sections.sum::<usize>()
    }

    /// Serialise to text (without BOM).
    pub fn to_ass_string(&self) -> String {
        let mut w = Writer {
            out: String::with_capacity(self.written_len_hint()),
            default_ending: self.default_ending,
            last_unterminated: false,
        };
        w.document(self);
        w.out
    }

    /// Serialise to UTF-8 bytes, with BOM if the source had one.
    pub fn to_utf8_bytes(&self) -> Vec<u8> {
        let s = self.to_ass_string();
        let mut v = Vec::with_capacity(s.len() + 3);
        if self.bom {
            v.extend_from_slice(b"\xEF\xBB\xBF");
        }
        v.extend_from_slice(s.as_bytes());
        v
    }

    // ---- section access ------------------------------------------------

    pub fn version(&self) -> AssVersion {
        if let Some(s) = self.styles_section() {
            return s.version;
        }
        match self
            .info("ScriptType")
            .map(|s| s.trim().to_ascii_lowercase())
        {
            Some(t) if t == "v4.00" => AssVersion::Ssa,
            Some(t) if t == "v4.00++" => AssVersion::AssPlusPlus,
            _ => AssVersion::Ass,
        }
    }

    pub(crate) fn find_section(&self, kind: SectionKind) -> Option<usize> {
        self.sections.iter().position(|s| {
            s.kind == kind
                && match (&s.body, kind) {
                    (
                        SectionBody::Info(_),
                        SectionKind::ScriptInfo | SectionKind::ProjectGarbage,
                    ) => true,
                    (SectionBody::Styles(_), SectionKind::Styles) => true,
                    (SectionBody::Events(_), SectionKind::Events) => true,
                    (SectionBody::Raw(_), _) => !matches!(
                        kind,
                        SectionKind::ScriptInfo
                            | SectionKind::ProjectGarbage
                            | SectionKind::Styles
                            | SectionKind::Events
                    ),
                    _ => false,
                }
        })
    }

    pub fn info_section(&self) -> Option<&InfoSection> {
        self.kv_section(SectionKind::ScriptInfo)
    }

    pub fn kv_section(&self, kind: SectionKind) -> Option<&InfoSection> {
        let i = self.find_section(kind)?;
        match &self.sections[i].body {
            SectionBody::Info(s) => Some(s),
            _ => None,
        }
    }

    fn kv_section_mut(&mut self, kind: SectionKind) -> &mut InfoSection {
        let i = match self.find_section(kind) {
            Some(i) => i,
            None => {
                let header = match kind {
                    SectionKind::ProjectGarbage => "[Aegisub Project Garbage]",
                    _ => "[Script Info]",
                };
                let pos = match kind {
                    SectionKind::ScriptInfo => 0,
                    // garbage goes after script info
                    _ => self
                        .find_section(SectionKind::ScriptInfo)
                        .map(|i| i + 1)
                        .unwrap_or(0),
                };
                self.insert_section_with_spacing(
                    pos,
                    Section {
                        kind,
                        header: RawLine::new(header, self.default_ending),
                        body: SectionBody::Info(InfoSection {
                            entries: Vec::new(),
                            trailing: Vec::new(),
                        }),
                    },
                );
                pos
            }
        };
        match &mut Arc::make_mut(&mut self.sections[i]).body {
            SectionBody::Info(s) => s,
            _ => unreachable!(),
        }
    }

    /// Insert a section and keep the blank-line separation that Aegisub writes
    /// between sections.
    pub(crate) fn insert_section_with_spacing(&mut self, pos: usize, mut sec: Section) {
        let le = self.default_ending;
        if pos > 0 {
            // ensure previous section ends with a blank line
            let prev = Arc::make_mut(&mut self.sections[pos - 1]);
            let trailing = section_trailing_mut(&mut prev.body);
            let ends_blank = match trailing {
                Some(t) => t.last().is_some_and(|l| l.text.trim().is_empty()),
                None => true,
            };
            if !ends_blank && let Some(t) = section_trailing_mut(&mut prev.body) {
                fix_last_ending(t, le);
                t.push(RawLine::new("", le));
            }
        }
        if pos < self.sections.len()
            && let Some(t) = section_trailing_mut(&mut sec.body)
        {
            t.push(RawLine::new("", le));
        }
        self.sections.insert(pos, Arc::new(sec));
    }

    pub fn styles_section(&self) -> Option<&StyleSection> {
        let i = self.find_section(SectionKind::Styles)?;
        match &self.sections[i].body {
            SectionBody::Styles(s) => Some(s),
            _ => None,
        }
    }

    pub fn ensure_styles(&mut self) -> &mut StyleSection {
        let i = match self.find_section(SectionKind::Styles) {
            Some(i) => i,
            None => {
                let version = self.version();
                let pos = self.find_section(SectionKind::Events).unwrap_or_else(|| {
                    self.find_section(SectionKind::ScriptInfo)
                        .map(|i| i + 1)
                        .unwrap_or(0)
                });
                let pos = pos.max(
                    self.find_section(SectionKind::ProjectGarbage)
                        .map(|i| i + 1)
                        .unwrap_or(0)
                        .min(self.sections.len()),
                );
                let le = self.default_ending;
                self.insert_section_with_spacing(
                    pos,
                    Section {
                        kind: SectionKind::Styles,
                        header: RawLine::new(version.styles_header(), le),
                        body: SectionBody::Styles(StyleSection {
                            version,
                            pre_format: Vec::new(),
                            format: Some(FormatLine {
                                fields: StyleField::default_format(version),
                                orig: None,
                                ending: le,
                            }),
                            entries: Vec::new(),
                            trailing: Vec::new(),
                        }),
                    },
                );
                pos
            }
        };
        match &mut Arc::make_mut(&mut self.sections[i]).body {
            SectionBody::Styles(s) => s,
            _ => unreachable!(),
        }
    }

    pub fn events_section(&self) -> Option<&EventSection> {
        let i = self.find_section(SectionKind::Events)?;
        match &self.sections[i].body {
            SectionBody::Events(s) => Some(s),
            _ => None,
        }
    }

    pub fn ensure_events(&mut self) -> &mut EventSection {
        let i = match self.find_section(SectionKind::Events) {
            Some(i) => i,
            None => {
                let version = self.version();
                let pos = self
                    .find_section(SectionKind::Styles)
                    .map(|i| i + 1)
                    .or_else(|| self.find_section(SectionKind::ScriptInfo).map(|i| i + 1))
                    .unwrap_or(self.sections.len());
                let le = self.default_ending;
                self.insert_section_with_spacing(
                    pos,
                    Section {
                        kind: SectionKind::Events,
                        header: RawLine::new("[Events]", le),
                        body: SectionBody::Events(EventSection {
                            pre_format: Vec::new(),
                            format: Some(FormatLine {
                                fields: EventField::default_format(version),
                                orig: None,
                                ending: le,
                            }),
                            entries: Vec::new(),
                            trailing: Vec::new(),
                        }),
                    },
                );
                pos
            }
        };
        match &mut Arc::make_mut(&mut self.sections[i]).body {
            SectionBody::Events(s) => s,
            _ => unreachable!(),
        }
    }

    // ---- script info ---------------------------------------------------

    /// Value of a `[Script Info]` key (case-insensitive, first match).
    pub fn info(&self, key: &str) -> Option<&str> {
        self.kv_get(SectionKind::ScriptInfo, key)
    }

    pub fn kv_get(&self, kind: SectionKind, key: &str) -> Option<&str> {
        self.kv_section(kind)?
            .entries
            .iter()
            .find(|e| e.key.eq_ignore_ascii_case(key))
            .map(|e| e.value.as_str())
    }

    pub fn set_info(&mut self, key: &str, value: &str) {
        self.kv_set(SectionKind::ScriptInfo, key, value)
    }

    pub fn kv_set(&mut self, kind: SectionKind, key: &str, value: &str) {
        let le = self.default_ending;
        let sec = self.kv_section_mut(kind);
        if let Some(e) = sec
            .entries
            .iter_mut()
            .find(|e| e.key.eq_ignore_ascii_case(key))
        {
            e.value = value.to_string();
        } else {
            if let Some(last) = sec.entries.last_mut()
                && last.ending == LineEnding::None
            {
                last.ending = le;
            }
            sec.entries.push(InfoEntry {
                leading: Vec::new(),
                key: key.to_string(),
                value: value.to_string(),
                orig: None,
                ending: le,
            });
        }
    }

    pub fn remove_info(&mut self, key: &str) -> bool {
        self.kv_remove(SectionKind::ScriptInfo, key)
    }

    pub fn kv_remove(&mut self, kind: SectionKind, key: &str) -> bool {
        if self.find_section(kind).is_none() {
            return false;
        }
        let sec = self.kv_section_mut(kind);
        let before = sec.entries.len();
        sec.entries.retain(|e| !e.key.eq_ignore_ascii_case(key));
        before != sec.entries.len()
    }

    /// `PlayResX`/`PlayResY` with the defaults libass applies when they are
    /// missing (one is derived from the other, or 384×288).
    pub fn play_res(&self) -> (i32, i32) {
        let x = self
            .info("PlayResX")
            .and_then(|v| v.trim().parse::<i32>().ok())
            .filter(|&v| v > 0);
        let y = self
            .info("PlayResY")
            .and_then(|v| v.trim().parse::<i32>().ok())
            .filter(|&v| v > 0);
        match (x, y) {
            (Some(x), Some(y)) => (x, y),
            (None, None) => (384, 288),
            (Some(x), None) => (
                x,
                if x == 1280 {
                    1024
                } else {
                    (x as i64 * 3 / 4) as i32
                },
            ),
            (None, Some(y)) => (
                if y == 1024 {
                    1280
                } else {
                    (y as i64 * 4 / 3) as i32
                },
                y,
            ),
        }
    }

    // ---- styles --------------------------------------------------------

    pub fn styles(&self) -> impl Iterator<Item = &Style> {
        self.styles_section()
            .into_iter()
            .flat_map(|s| s.entries.iter().map(|e| &e.style))
    }

    pub fn style_count(&self) -> usize {
        self.styles_section().map_or(0, |s| s.entries.len())
    }

    /// Style by name. Like VSFilter/libass, the *last* style with a given
    /// name wins and lookup is case-sensitive, with `*Default` fallback
    /// handled by the renderer, not here.
    pub fn style(&self, name: &str) -> Option<&Style> {
        let name = name.trim_start_matches('*');
        self.styles_section()?
            .entries
            .iter()
            .rev()
            .map(|e| &e.style)
            .find(|s| s.name == name)
    }

    /// The style an edit of `name` means: the last one of that very name, else the last whose
    /// name differs only in case, which is the same style to Aegisub.
    pub fn style_index(&self, name: &str) -> Option<usize> {
        let entries = &self.styles_section()?.entries;
        let exact = entries.iter().rposition(|e| e.style.name == name);
        exact.or_else(|| {
            let name = name.to_lowercase();
            (entries.iter()).rposition(|e| e.style.name.to_lowercase() == name)
        })
    }

    pub fn add_style(&mut self, style: Style) -> usize {
        let le = self.default_ending;
        let sec = self.ensure_styles();
        if let Some(last) = sec.entries.last_mut()
            && last.ending == LineEnding::None
        {
            Arc::make_mut(last).ending = le;
        }
        sec.entries.push(Arc::new(StyleEntry {
            leading: Vec::new(),
            style,
            orig: None,
            ending: le,
        }));
        sec.entries.len() - 1
    }

    pub fn style_mut(&mut self, idx: usize) -> Option<&mut Style> {
        let sec = self.ensure_styles();
        sec.entries
            .get_mut(idx)
            .map(|e| &mut Arc::make_mut(e).style)
    }

    pub fn remove_style(&mut self, idx: usize) -> Option<Style> {
        let sec = self.ensure_styles();
        if idx >= sec.entries.len() {
            return None;
        }
        let e = sec.entries.remove(idx);
        let e = Arc::unwrap_or_clone(e);
        reattach_leading(
            e.leading,
            sec.entries
                .get_mut(idx)
                .map(|n| &mut Arc::make_mut(n).leading),
            &mut sec.trailing,
        );
        Some(e.style)
    }

    /// Put the styles in `order` (old indices); comments above a style move
    /// with it. False, and nothing changes, unless `order` is a permutation.
    pub fn reorder_styles(&mut self, order: &[usize]) -> bool {
        let le = self.default_ending;
        let sec = self.ensure_styles();
        let n = sec.entries.len();
        let mut seen = vec![false; n];
        if order.len() != n
            || order
                .iter()
                .any(|&i| i >= n || std::mem::replace(&mut seen[i], true))
        {
            return false;
        }
        let eof_without_newline = sec
            .entries
            .last()
            .is_some_and(|e| e.ending == LineEnding::None);
        let mut entries: Vec<_> = order.iter().map(|&i| sec.entries[i].clone()).collect();
        for e in &mut entries {
            if e.ending == LineEnding::None {
                Arc::make_mut(e).ending = le;
            }
        }
        if eof_without_newline && let Some(last) = entries.last_mut() {
            Arc::make_mut(last).ending = LineEnding::None;
        }
        sec.entries = entries;
        true
    }

    // ---- events --------------------------------------------------------

    pub fn events(&self) -> &[Arc<EventEntry>] {
        self.events_section().map_or(&[], |s| &s.entries)
    }

    pub fn event_count(&self) -> usize {
        self.events().len()
    }

    pub fn event(&self, idx: usize) -> Option<&Event> {
        self.events().get(idx).map(|e| &e.event)
    }

    pub fn event_id(&self, idx: usize) -> Option<EventId> {
        self.events().get(idx).map(|e| e.id)
    }

    pub fn index_of_id(&self, id: EventId) -> Option<usize> {
        self.events().iter().position(|e| e.id == id)
    }

    pub fn event_mut(&mut self, idx: usize) -> Option<&mut Event> {
        self.ensure_events()
            .entries
            .get_mut(idx)
            .map(|e| &mut Arc::make_mut(e).event)
    }

    /// What one change does to many lines: `f(document, k, event)` for the event at each `at[k]`
    /// gives the one to take its place, or `None` to leave it, shared with the undo history as it
    /// is. Many lines are worked out side by side on several threads, so `f` sees the document as
    /// it was before any of them changed. Returns how many did.
    pub fn map_events(
        &mut self,
        at: &[usize],
        f: impl Fn(&Document, usize, &Event) -> Option<Event> + Sync,
    ) -> usize {
        // under a millisecond of tag parsing: less is not worth a thread
        const PER_THREAD: usize = 256;
        let doc = &*self;
        let changed = crate::par::map_chunks(at, PER_THREAD, |first, chunk| {
            let events = doc.events();
            (chunk.iter().enumerate())
                .filter_map(|(k, &i)| {
                    let e = events.get(i)?;
                    let event = f(doc, first + k, &e.event)?;
                    let entry = EventEntry {
                        id: e.id,
                        leading: e.leading.clone(),
                        event,
                        orig: e.orig.clone(),
                        format: e.format.clone(),
                        ending: e.ending,
                    };
                    Some((i, Arc::new(entry)))
                })
                .collect::<Vec<_>>()
        });
        let n = changed.iter().map(Vec::len).sum();
        if n > 0 {
            let entries = self.event_entries_mut();
            for (i, entry) in changed.into_iter().flatten() {
                entries[i] = entry;
            }
        }
        n
    }

    /// [`map_events`](Self::map_events) of what changes nothing but the text; a text that comes
    /// back as it was is no change.
    pub fn map_texts(
        &mut self,
        at: &[usize],
        f: impl Fn(&Document, usize, &Event) -> Option<String> + Sync,
    ) -> usize {
        self.map_events(at, |doc, k, ev| {
            (f(doc, k, ev))
                .filter(|text| *text != ev.text)
                .map(|text| ev.with_text(text))
        })
    }

    pub fn push_event(&mut self, ev: Event) -> usize {
        let n = self.event_count();
        self.insert_event(n, ev);
        n
    }

    pub fn insert_event(&mut self, idx: usize, event: Event) -> EventId {
        let id = self.alloc_id();
        let le = self.default_ending;
        let sec = self.ensure_events();
        let idx = idx.min(sec.entries.len());
        if idx == sec.entries.len()
            && let Some(last) = sec.entries.last_mut()
            && last.ending == LineEnding::None
        {
            Arc::make_mut(last).ending = le;
        }
        sec.entries.insert(
            idx,
            Arc::new(EventEntry {
                id,
                leading: Vec::new(),
                event,
                orig: None,
                format: None,
                ending: le,
            }),
        );
        id
    }

    pub fn remove_event(&mut self, idx: usize) -> Option<Event> {
        let sec = self.ensure_events();
        if idx >= sec.entries.len() {
            return None;
        }
        let e = Arc::unwrap_or_clone(sec.entries.remove(idx));
        let was_last_unterminated = e.ending == LineEnding::None;
        reattach_leading(
            e.leading,
            sec.entries
                .get_mut(idx)
                .map(|n| &mut Arc::make_mut(n).leading),
            &mut sec.trailing,
        );
        if was_last_unterminated
            && idx == sec.entries.len()
            && sec.trailing.is_empty()
            && let Some(last) = sec.entries.last_mut()
        {
            Arc::make_mut(last).ending = LineEnding::None;
        }
        Some(e.event)
    }

    /// [`insert_event`](Self::insert_event) for many events in one pass:
    /// `items` are `(index in the current list, event)` in ascending order.
    /// Returns the new indices.
    pub fn insert_events(&mut self, items: Vec<(usize, Event)>) -> Vec<usize> {
        debug_assert!(items.is_sorted_by_key(|i| i.0));
        let first_id = self.next_id;
        self.next_id += items.len() as EventId;
        let le = self.default_ending;
        let sec = self.ensure_events();
        let n = sec.entries.len();
        if items.last().is_some_and(|i| i.0 >= n)
            && let Some(last) = sec.entries.last_mut()
            && last.ending == LineEnding::None
        {
            Arc::make_mut(last).ending = le;
        }
        let old = std::mem::replace(&mut sec.entries, Vec::with_capacity(n + items.len()));
        let mut items = (first_id..).zip(items).peekable();
        let mut out = Vec::new();
        let mut old = old.into_iter().enumerate();
        loop {
            let next = old.next();
            let at = next.as_ref().map_or(usize::MAX, |(i, _)| *i);
            while let Some((id, (_, event))) = items.next_if(|(_, (i, _))| *i <= at) {
                out.push(sec.entries.len());
                sec.entries.push(Arc::new(EventEntry {
                    id,
                    leading: Vec::new(),
                    event,
                    orig: None,
                    format: None,
                    ending: le,
                }));
            }
            match next {
                Some((_, e)) => sec.entries.push(e),
                None => break,
            }
        }
        out
    }

    /// [`remove_event`](Self::remove_event) for many events in one pass
    /// (`rows` ascending, no duplicates). Returns how many were removed.
    pub fn remove_events(&mut self, rows: &[usize]) -> usize {
        debug_assert!(rows.is_sorted() && rows.windows(2).all(|w| w[0] != w[1]));
        let sec = self.ensure_events();
        let n = sec.entries.len();
        let last_unterminated =
            n > 0 && rows.last() == Some(&(n - 1)) && sec.entries[n - 1].ending == LineEnding::None;
        let mut gone = rows.iter().copied().filter(|&r| r < n).peekable();
        let mut removed = 0;
        // comments of removed lines move to the next kept line, as remove_event does
        let mut carry: Vec<RawLine> = Vec::new();
        let old = std::mem::take(&mut sec.entries);
        for (i, e) in old.into_iter().enumerate() {
            if gone.next_if_eq(&i).is_some() {
                removed += 1;
                // copy the comments only: the entry may be shared with an undo state
                carry.extend(
                    e.leading
                        .iter()
                        .filter(|l| !l.text.trim().is_empty())
                        .cloned(),
                );
                continue;
            }
            let mut e = e;
            if !carry.is_empty() {
                let lead = &mut Arc::make_mut(&mut e).leading;
                carry.append(lead);
                *lead = std::mem::take(&mut carry);
            }
            sec.entries.push(e);
        }
        if !carry.is_empty() {
            carry.append(&mut sec.trailing);
            sec.trailing = carry;
        } else if last_unterminated
            && sec.trailing.is_empty()
            && let Some(last) = sec.entries.last_mut()
        {
            Arc::make_mut(last).ending = LineEnding::None;
        }
        removed
    }

    /// Remove all events for which `keep` returns false.
    pub fn retain_events(&mut self, mut keep: impl FnMut(&Event) -> bool) -> usize {
        let gone: Vec<usize> = (self.events().iter().enumerate())
            .filter(|(_, e)| !keep(&e.event))
            .map(|(i, _)| i)
            .collect();
        self.remove_events(&gone)
    }

    /// Mutable access to the raw entry vector (for bulk operations such as
    /// sorting). Callers must not create duplicate ids.
    pub fn event_entries_mut(&mut self) -> &mut Vec<Arc<EventEntry>> {
        &mut self.ensure_events().entries
    }

    /// Clone of an event entry with a fresh id (for duplicate/paste).
    pub fn new_entry(&mut self, event: Event) -> Arc<EventEntry> {
        let id = self.alloc_id();
        Arc::new(EventEntry {
            id,
            leading: Vec::new(),
            event,
            orig: None,
            format: None,
            ending: self.default_ending,
        })
    }

    pub fn raw_section(&self, kind: SectionKind) -> Option<&[RawLine]> {
        let i = self.find_section(kind)?;
        match &self.sections[i].body {
            SectionBody::Raw(l) => Some(l),
            _ => None,
        }
    }
}

pub(crate) fn section_trailing_mut(body: &mut SectionBody) -> Option<&mut Vec<RawLine>> {
    match body {
        SectionBody::Info(s) => Some(&mut s.trailing),
        SectionBody::Styles(s) => Some(&mut s.trailing),
        SectionBody::Events(s) => Some(&mut s.trailing),
        SectionBody::Raw(l) => Some(l),
    }
}

pub(crate) fn fix_last_ending(lines: &mut [RawLine], le: LineEnding) {
    if let Some(l) = lines.last_mut()
        && l.ending == LineEnding::None
    {
        l.ending = le;
    }
}

/// Comments attached to a removed entry move to the next entry (or the
/// section trailer) so they are not silently lost.
fn reattach_leading(
    leading: Vec<RawLine>,
    next: Option<&mut Vec<RawLine>>,
    trailing: &mut Vec<RawLine>,
) {
    if leading.is_empty() {
        return;
    }
    let keep: Vec<RawLine> = leading
        .into_iter()
        .filter(|l| !l.text.trim().is_empty())
        .collect();
    if keep.is_empty() {
        return;
    }
    match next {
        Some(n) => {
            let mut v = keep;
            v.append(n);
            *n = v;
        }
        None => {
            let mut v = keep;
            v.append(trailing);
            *trailing = v;
        }
    }
}

// ---------------------------------------------------------------------------
// Parser
// ---------------------------------------------------------------------------

#[derive(Default)]
struct Parser {
    warnings: Vec<ParseWarning>,
}

enum Cur {
    None,
    Section(usize),
}

/// The fewest event lines a thread reads: a script of under twice as many is read by the
/// thread that parses it.
const EVENTS_PER_THREAD: usize = 4096;

/// An event line met in the events section, to be read with the others ([`Parser::finish_events`]).
struct EventJob<'a> {
    /// 1-based, for a warning.
    lineno: usize,
    text: &'a str,
    /// Where the fields begin in `text`, after `Dialogue: `.
    fields: usize,
    ending: LineEnding,
    kind: EventKind,
    /// Which of the formats met so far the line is in.
    format: usize,
    /// The comments and blank lines before it.
    leading: Vec<RawLine>,
}

impl Parser {
    fn run(mut self, src: &str) -> (Document, Vec<ParseWarning>) {
        let (bom, src) = match src.strip_prefix('\u{feff}') {
            Some(r) => (true, r),
            None => (false, src),
        };
        let lines = split_lines(src);
        let mut doc = Document::empty();
        doc.bom = bom;
        doc.default_ending = dominant_ending(lines.iter().map(|(_, e)| e));
        let mut cur = Cur::None;
        // pending leading lines for the next entry of the current section
        let mut pending: Vec<RawLine> = Vec::new();
        // version guess for events when no styles section precedes them
        let mut version_hint: Option<AssVersion> = None;
        // a later Format line in the current section overrides its first one
        let mut style_fmt: Option<Vec<StyleField>> = None;
        let mut event_fmt: Option<Vec<EventField>> = None;
        // the event lines of the events section, read once the section is through
        // (`finish_events`), and the formats they are in (one, but for a later Format line)
        let mut jobs: Vec<EventJob<'_>> = Vec::new();
        let mut formats: Vec<Vec<EventField>> = Vec::new();
        // inside the data of a `[Fonts]`/`[Graphics]` entry, where a line can look like a
        // section header (Aegisub's `ParseAttachmentLine`)
        let mut in_attachment = false;

        for (lineno0, (text, ending)) in lines.iter().enumerate() {
            let lineno = lineno0 + 1;
            // a copy of the line, made only where the line is kept as it is
            let raw = || RawLine::new(*text, *ending);
            let trimmed = text.trim();

            if in_attachment {
                if let Cur::Section(i) = cur
                    && crate::attachments::is_data_line(text)
                    && let SectionBody::Raw(l) = &mut Arc::make_mut(&mut doc.sections[i]).body
                {
                    // a line shorter than a full one is the entry's last
                    in_attachment = text.len() == crate::attachments::DATA_LINE_LEN;
                    l.push(raw());
                    continue;
                }
                in_attachment = false;
            }

            // Section header?
            if trimmed.starts_with('[') && trimmed.ends_with(']') && trimmed.len() >= 2 {
                // flush pending to current section trailer
                self.finish_events(&mut doc, &cur, &mut jobs, &formats);
                self.flush_pending(&mut doc, &cur, &mut pending);
                (style_fmt, event_fmt) = (None, None);
                let (mut kind, ver) = SectionKind::from_header(trimmed);
                // A second section of styles or events goes on with the first one (Aegisub, libass):
                // its header is a line kept as it is before the lines that follow it.
                if let Some(i) = doc.sections.iter().position(|s| match &s.body {
                    SectionBody::Styles(b) => Some(b.version) == ver && kind == SectionKind::Styles,
                    SectionBody::Events(_) => kind == SectionKind::Events,
                    _ => false,
                }) {
                    // the lines after its last entry come before the header, and a later Format
                    // line there is stays in force
                    let last_format = |l: &[RawLine]| {
                        (l.iter().rev().find_map(raw_format_line)).map(str::to_string)
                    };
                    match &mut Arc::make_mut(&mut doc.sections[i]).body {
                        SectionBody::Styles(s) => {
                            if s.format.is_none() && s.entries.is_empty() {
                                pending = std::mem::take(&mut s.pre_format);
                            } else {
                                pending = std::mem::take(&mut s.trailing);
                                style_fmt = last_format(&pending)
                                    .or_else(|| {
                                        (s.entries.iter().rev())
                                            .find_map(|e| last_format(&e.leading))
                                    })
                                    .map(|f| f.split(',').map(StyleField::from_name).collect());
                            }
                        }
                        SectionBody::Events(s) => {
                            if s.format.is_none() && s.entries.is_empty() {
                                pending = std::mem::take(&mut s.pre_format);
                            } else {
                                pending = std::mem::take(&mut s.trailing);
                                event_fmt = last_format(&pending)
                                    .or_else(|| {
                                        (s.entries.iter().rev())
                                            .find_map(|e| last_format(&e.leading))
                                    })
                                    .map(|f| f.split(',').map(EventField::from_name).collect());
                            }
                        }
                        _ => {}
                    }
                    pending.push(raw());
                    cur = Cur::Section(i);
                    continue;
                }
                // Other duplicate typed sections are kept verbatim.
                let dup = matches!(
                    kind,
                    SectionKind::ScriptInfo | SectionKind::Styles | SectionKind::Events
                ) && doc
                    .sections
                    .iter()
                    .any(|s| s.kind == kind && !matches!(s.body, SectionBody::Raw(_)));
                if dup {
                    self.warn(lineno, Problem::SecondSection(trimmed.to_string()));
                }
                let body = if dup {
                    SectionBody::Raw(Vec::new())
                } else {
                    match kind {
                        SectionKind::ScriptInfo | SectionKind::ProjectGarbage => {
                            SectionBody::Info(InfoSection {
                                entries: Vec::new(),
                                trailing: Vec::new(),
                            })
                        }
                        SectionKind::Styles => {
                            let v = ver.unwrap_or_default();
                            version_hint = Some(v);
                            SectionBody::Styles(StyleSection {
                                version: v,
                                pre_format: Vec::new(),
                                format: None,
                                entries: Vec::new(),
                                trailing: Vec::new(),
                            })
                        }
                        SectionKind::Events => SectionBody::Events(EventSection {
                            pre_format: Vec::new(),
                            format: None,
                            entries: Vec::new(),
                            trailing: Vec::new(),
                        }),
                        _ => SectionBody::Raw(Vec::new()),
                    }
                };
                if dup {
                    kind = SectionKind::Other;
                }
                doc.sections.push(Arc::new(Section {
                    kind,
                    header: raw(),
                    body,
                }));
                cur = Cur::Section(doc.sections.len() - 1);
                continue;
            }

            let si = match cur {
                Cur::None => {
                    doc.preamble.push(raw());
                    continue;
                }
                Cur::Section(i) => i,
            };

            // Script type hint from [Script Info] before any styles section.
            let kind = doc.sections[si].kind;
            match &mut Arc::make_mut(&mut doc.sections[si]).body {
                SectionBody::Raw(l) => {
                    in_attachment = crate::attachments::starts_entry(text, kind);
                    l.push(raw())
                }
                SectionBody::Info(sec) => {
                    if trimmed.is_empty() || trimmed.starts_with(';') || trimmed.starts_with("!:") {
                        pending.push(raw());
                        continue;
                    }
                    match split_key(text) {
                        Some((key, p)) => {
                            let key = key.trim().to_string();
                            if key.eq_ignore_ascii_case("ScriptType") && version_hint.is_none() {
                                version_hint = match text[p..].trim().to_ascii_lowercase().as_str()
                                {
                                    "v4.00" => Some(AssVersion::Ssa),
                                    "v4.00++" => Some(AssVersion::AssPlusPlus),
                                    _ => Some(AssVersion::Ass),
                                };
                            }
                            sec.entries.push(InfoEntry {
                                leading: std::mem::take(&mut pending),
                                key,
                                value: text[p..].to_string(),
                                orig: Some((*text).into()),
                                ending: *ending,
                            });
                        }
                        None => pending.push(raw()),
                    }
                }
                SectionBody::Styles(sec) => {
                    if trimmed.is_empty() || trimmed.starts_with(';') || trimmed.starts_with("!:") {
                        pending.push(raw());
                        continue;
                    }
                    let Some((key, p)) = split_key(text) else {
                        self.warn(lineno, Problem::NoKey { styles: true });
                        pending.push(raw());
                        continue;
                    };
                    let key_l = key.trim().to_ascii_lowercase();
                    if key_l == "format" {
                        let fields: Vec<StyleField> =
                            text[p..].split(',').map(StyleField::from_name).collect();
                        if sec.format.is_none() && sec.entries.is_empty() {
                            sec.pre_format = std::mem::take(&mut pending);
                            sec.format = Some(FormatLine {
                                fields,
                                orig: Some((*text).into()),
                                ending: *ending,
                            });
                        } else {
                            // A later Format line: keep verbatim; the writer
                            // re-detects it to keep field order consistent.
                            style_fmt = Some(fields);
                            pending.push(raw());
                        }
                    } else if key_l == "style" {
                        let default;
                        let fmt: &[StyleField] = match (&style_fmt, &sec.format) {
                            (Some(f), _) => f,
                            (None, Some(f)) => &f.fields,
                            (None, None) => {
                                default = StyleField::default_format(sec.version);
                                &default
                            }
                        };
                        let (fields, complete) = split_fields(&text[p..], fmt.len());
                        if !complete {
                            self.warn(lineno, Problem::Short { styles: true });
                        }
                        let mut style = Style::default();
                        for (f, v) in fmt.iter().zip(fields) {
                            style.set_field(f, v, sec.version);
                        }
                        sec.entries.push(Arc::new(StyleEntry {
                            leading: std::mem::take(&mut pending),
                            style,
                            orig: Some((*text).into()),
                            ending: *ending,
                        }));
                    } else {
                        let key = key.trim().to_string();
                        self.warn(lineno, Problem::UnknownKey { key, styles: true });
                        pending.push(raw());
                    }
                }
                SectionBody::Events(sec) => {
                    if trimmed.is_empty() || trimmed.starts_with(';') || trimmed.starts_with("!:") {
                        pending.push(raw());
                        continue;
                    }
                    let Some((key, p)) = split_key(text) else {
                        self.warn(lineno, Problem::NoKey { styles: false });
                        pending.push(raw());
                        continue;
                    };
                    let key_t = key.trim();
                    if key_t.eq_ignore_ascii_case("format") {
                        let fields: Vec<EventField> =
                            text[p..].split(',').map(EventField::from_name).collect();
                        if sec.format.is_none() && sec.entries.is_empty() && jobs.is_empty() {
                            sec.pre_format = std::mem::take(&mut pending);
                            sec.format = Some(FormatLine {
                                fields,
                                orig: Some((*text).into()),
                                ending: *ending,
                            });
                        } else {
                            event_fmt = Some(fields);
                            pending.push(raw());
                        }
                    } else if let Some(kind) = EventKind::from_key(key_t) {
                        let default;
                        let fmt: &[EventField] = match (&event_fmt, &sec.format) {
                            (Some(f), _) => f,
                            (None, Some(f)) => &f.fields,
                            (None, None) => {
                                default =
                                    EventField::default_format(version_hint.unwrap_or_default());
                                &default
                            }
                        };
                        if formats.last().is_none_or(|f| f.as_slice() != fmt) {
                            formats.push(fmt.to_vec());
                        }
                        jobs.push(EventJob {
                            lineno,
                            text,
                            fields: p,
                            ending: *ending,
                            kind,
                            format: formats.len() - 1,
                            leading: std::mem::take(&mut pending),
                        });
                    } else {
                        let key = key_t.to_string();
                        self.warn(lineno, Problem::UnknownKey { key, styles: false });
                        pending.push(raw());
                    }
                }
            }
        }
        self.finish_events(&mut doc, &cur, &mut jobs, &formats);
        self.flush_pending(&mut doc, &cur, &mut pending);
        // the event lines' warnings came when their section was through: by line again
        self.warnings.sort_by_key(|w| w.line);
        (doc, self.warnings)
    }

    /// Reads the event lines the loop put off (`jobs`) into the events section `cur`, the
    /// lines split over the machine's cores when there are enough of them: a line's fields are
    /// its own business, and a heavily typeset script is all event lines (155 MB of them
    /// take a third of the time this way).
    fn finish_events(
        &mut self,
        doc: &mut Document,
        cur: &Cur,
        jobs: &mut Vec<EventJob<'_>>,
        formats: &[Vec<EventField>],
    ) {
        let Cur::Section(i) = *cur else { return };
        if jobs.is_empty() {
            return;
        }
        let first_id = doc.next_id;
        doc.next_id += jobs.len() as EventId;
        // the formats that are not the section's own (the first in use when it names none)
        let own = match &doc.sections[i].body {
            SectionBody::Events(EventSection {
                format: Some(f), ..
            }) => &f.fields,
            _ => &formats[0],
        };
        let others: Vec<Option<Arc<Vec<EventField>>>> = (formats.iter())
            .map(|f| (f != own).then(|| Arc::new(f.clone())))
            .collect();
        let read = crate::par::map_chunks_mut(jobs, EVENTS_PER_THREAD, |first, jobs| {
            let mut short = Vec::new();
            let entries: Vec<Arc<EventEntry>> = jobs
                .iter_mut()
                .enumerate()
                .map(|(k, job)| {
                    let fmt = &formats[job.format];
                    let (fields, complete) = split_fields(&job.text[job.fields..], fmt.len());
                    if !complete {
                        short.push(job.lineno);
                    }
                    let mut event = Event {
                        kind: job.kind,
                        ..Default::default()
                    };
                    for (f, v) in fmt.iter().zip(fields) {
                        event.set_field(f, v);
                    }
                    Arc::new(EventEntry {
                        id: first_id + (first + k) as EventId,
                        leading: std::mem::take(&mut job.leading),
                        event,
                        orig: Some(job.text.into()),
                        format: others[job.format].clone(),
                        ending: job.ending,
                    })
                })
                .collect();
            (entries, short)
        });
        jobs.clear();
        let SectionBody::Events(sec) = &mut Arc::make_mut(&mut doc.sections[i]).body else {
            return;
        };
        for (entries, short) in read {
            sec.entries.extend(entries);
            for line in short {
                self.warn(line, Problem::Short { styles: false });
            }
        }
    }

    fn flush_pending(&mut self, doc: &mut Document, cur: &Cur, pending: &mut Vec<RawLine>) {
        if pending.is_empty() {
            return;
        }
        let Cur::Section(i) = *cur else {
            doc.preamble.append(pending);
            return;
        };
        match &mut Arc::make_mut(&mut doc.sections[i]).body {
            SectionBody::Info(s) => s.trailing.append(pending),
            SectionBody::Styles(s) => {
                if s.format.is_none() && s.entries.is_empty() {
                    s.pre_format.append(pending)
                } else {
                    s.trailing.append(pending)
                }
            }
            SectionBody::Events(s) => {
                if s.format.is_none() && s.entries.is_empty() {
                    s.pre_format.append(pending)
                } else {
                    s.trailing.append(pending)
                }
            }
            SectionBody::Raw(l) => l.append(pending),
        }
    }

    fn warn(&mut self, line: usize, problem: Problem) {
        self.warnings.push(ParseWarning { line, problem });
    }
}

/// Whether a line kept as it is among the styles or the events is a `Format:` line, which
/// the lines after it are then in.
pub fn is_format_line(l: &RawLine) -> bool {
    raw_format_line(l).is_some()
}

/// Detect a `Format:` line among raw lines (used for mid-section format changes).
fn raw_format_line(l: &RawLine) -> Option<&str> {
    let (key, p) = split_key(&l.text)?;
    key.trim()
        .eq_ignore_ascii_case("format")
        .then(|| &l.text[p..])
}

// ---------------------------------------------------------------------------
// Writer
// ---------------------------------------------------------------------------

struct Writer {
    out: String,
    default_ending: LineEnding,
    last_unterminated: bool,
}

impl Writer {
    fn line(&mut self, text: &str, ending: LineEnding) {
        self.out.push_str(text);
        // An unterminated line can only legitimately be the last one; the
        // caller fixes up the final ending afterwards.
        let e = if ending == LineEnding::None {
            self.default_ending
        } else {
            ending
        };
        self.out.push_str(e.as_str());
        self.last_unterminated = ending == LineEnding::None;
    }

    fn raw(&mut self, l: &RawLine) {
        self.line(&l.text, l.ending);
    }

    fn raws(&mut self, ls: &[RawLine]) {
        for l in ls {
            self.raw(l);
        }
    }

    fn document(&mut self, doc: &Document) {
        self.raws(&doc.preamble);
        let version = doc.version();
        for sec in &doc.sections {
            self.raw(&sec.header);
            match &sec.body {
                SectionBody::Raw(l) => self.raws(l),
                SectionBody::Info(s) => {
                    for e in &s.entries {
                        self.raws(&e.leading);
                        self.info_entry(e);
                    }
                    self.raws(&s.trailing);
                }
                SectionBody::Styles(s) => {
                    self.raws(&s.pre_format);
                    let mut fmt = match &s.format {
                        Some(f) => {
                            self.format_line(f.orig.as_deref(), f.ending, || {
                                f.fields
                                    .iter()
                                    .map(|x| x.name(s.version).to_string())
                                    .collect()
                            });
                            f.fields.clone()
                        }
                        None => StyleField::default_format(s.version),
                    };
                    for e in &s.entries {
                        for l in &e.leading {
                            if let Some(f) = raw_format_line(l) {
                                fmt = f.split(',').map(StyleField::from_name).collect();
                            }
                            self.raw(l);
                        }
                        self.style_entry(e, &fmt, s.version);
                    }
                    self.raws(&s.trailing);
                }
                SectionBody::Events(s) if let Some(fmt) = one_format(s, version) => {
                    self.raws(&s.pre_format);
                    match &s.format {
                        Some(f) if f.fields == fmt => {
                            self.format_line(f.orig.as_deref(), f.ending, || names(&fmt))
                        }
                        None if fmt == EventField::default_format(version) => {}
                        _ => self.format_line(None, self.default_ending, || names(&fmt)),
                    }
                    let own = s.format.as_ref().map(|f| &f.fields);
                    for e in &s.entries {
                        self.raws_without_formats(&e.leading);
                        let read_in = e.format.as_deref().or(own);
                        let line = written_line(e, &fmt, read_in.is_none_or(|f| *f == fmt));
                        self.line(&line, e.ending);
                    }
                    self.raws_without_formats(&s.trailing);
                }
                SectionBody::Events(s) => {
                    self.raws(&s.pre_format);
                    let mut fmt = match &s.format {
                        Some(f) => {
                            self.format_line(f.orig.as_deref(), f.ending, || names(&f.fields));
                            f.fields.clone()
                        }
                        None => EventField::default_format(version),
                    };
                    for e in &s.entries {
                        for l in &e.leading {
                            if let Some(f) = raw_format_line(l) {
                                fmt = f.split(',').map(EventField::from_name).collect();
                            }
                            self.raw(l);
                        }
                        let line = written_line(e, &fmt, true);
                        self.line(&line, e.ending);
                    }
                    self.raws(&s.trailing);
                }
            }
        }
        if self.last_unterminated {
            let e = self.default_ending.as_str();
            self.out.truncate(self.out.len() - e.len());
        }
    }

    fn format_line(
        &mut self,
        orig: Option<&str>,
        ending: LineEnding,
        names: impl FnOnce() -> Vec<String>,
    ) {
        match orig {
            Some(o) => self.line(o, ending),
            None => {
                let s = format!("Format: {}", names().join(", "));
                self.line(&s, ending);
            }
        }
    }

    fn info_entry(&mut self, e: &InfoEntry) {
        if let Some(o) = e.orig.as_deref()
            && let Some((k, p)) = split_key(o)
            && k.trim() == e.key
            && o[p..] == *e.value
        {
            self.line(o, e.ending);
            return;
        }
        let s = match e
            .orig
            .as_deref()
            .and_then(|o| split_key(o).map(|(k, p)| (k, &o[..p])))
        {
            // keep original key spelling and separator when only the value changed
            Some((k, prefix)) if k.trim() == e.key => format!("{prefix}{}", e.value),
            _ => format!("{}: {}", e.key, e.value),
        };
        self.line(&s, e.ending);
    }

    fn style_entry(&mut self, e: &StyleEntry, fmt: &[StyleField], version: AssVersion) {
        if let Some(o) = e.orig.as_deref() {
            let reparsed = parse_style_line(o, fmt, version);
            if reparsed.as_ref() == Some(&e.style) {
                self.line(o, e.ending);
                return;
            }
        }
        let hint = e
            .orig
            .as_deref()
            .and_then(|o| split_key(o).map(|(_, p)| (&o[..p], split_fields(&o[p..], fmt.len()).0)));
        let mut s = String::with_capacity(128);
        match &hint {
            Some((prefix, _)) => s.push_str(prefix),
            None => s.push_str("Style: "),
        }
        for (i, f) in fmt.iter().enumerate() {
            if i > 0 {
                s.push(',');
            }
            let new = e.style.get_field(f, version);
            if let Some((_, fields)) = &hint
                && let Some(old) = fields.get(i)
            {
                let mut tmp = Style::default();
                tmp.set_field(f, old, version);
                if tmp.get_field(f, version) == new {
                    s.push_str(old);
                    continue;
                }
            }
            s.push_str(&new);
        }
        self.line(&s, e.ending);
    }

    /// The lines before an event but for the `Format:` lines and the second `[Events]` headers.
    fn raws_without_formats(&mut self, ls: &[RawLine]) {
        let header = |l: &RawLine| {
            let t = l.text.trim();
            t.starts_with('[') && SectionKind::from_header(t).0 == SectionKind::Events
        };
        for l in ls.iter().filter(|l| !is_format_line(l) && !header(l)) {
            self.raw(l);
        }
    }
}

fn names(fields: &[EventField]) -> Vec<String> {
    fields.iter().map(|x| x.name().to_string()).collect()
}

/// Whether the events' format `fmt` has a place for the field.
fn has_field(fmt: &[EventField], f: &EventField) -> bool {
    use EventField::*;
    match f {
        Marked => true, // says nothing that is kept
        MarginV | MarginT => fmt.contains(&MarginV) || fmt.contains(&MarginT),
        f => fmt.contains(f),
    }
}

/// The one format to write a section in when its lines do not fit the `Format:` lines they are
/// under: after a sort past a later one, or once a line got a value its format has no field for.
/// None when every line can be written where it is, as nearly always. The format is the first of
/// the section's own, the later ones and ASS's that has all the fields.
fn one_format(s: &EventSection, version: AssVersion) -> Option<Vec<EventField>> {
    let changes = |e: &EventEntry| e.leading.iter().any(is_format_line);
    let several = (s.entries.iter()).any(|e| e.format.is_some() || changes(e));
    let usual = EventField::default_format(version);
    let own = match &s.format {
        Some(f) => f.fields.clone(),
        None => usual.clone(),
    };
    let lacking: Vec<&EventField> = usual.iter().filter(|f| !has_field(&own, f)).collect();
    let empty = Event::default();
    let has_more =
        |e: &Arc<EventEntry>| (lacking.iter()).any(|f| e.event.get_field(f) != empty.get_field(f));
    let more = !lacking.is_empty() && s.entries.iter().any(has_more);
    if !several && !more {
        return None;
    }
    let mut formats = vec![own.clone()];
    for e in &s.entries {
        let later = (e.leading.iter().filter_map(raw_format_line))
            .map(|f| f.split(',').map(EventField::from_name).collect());
        for f in later.chain(e.format.as_deref().cloned()) {
            if !formats.contains(&f) {
                formats.push(f);
            }
        }
    }
    if more {
        formats.push(usual);
    }
    let mut now = own.clone();
    let fits = s.entries.iter().all(|e| {
        if let Some(f) = e.leading.iter().rev().find_map(raw_format_line) {
            now = f.split(',').map(EventField::from_name).collect();
        }
        (e.orig.is_none() || *e.format.as_deref().unwrap_or(&own) == now)
            && (formats.iter().flatten())
                .all(|f| has_field(&now, f) || e.event.get_field(f) == empty.get_field(f))
    });
    if fits {
        return None;
    }
    let ass = EventField::default_format(AssVersion::Ass);
    let all = |fmt: &[EventField]| formats.iter().flatten().all(|f| has_field(fmt, f));
    let whole = formats.iter().chain([&ass]).find(|f| all(f)).cloned();
    Some(whole.unwrap_or_else(|| {
        let mut fmt = ass;
        for f in formats.iter().flatten() {
            if !has_field(&fmt, f) {
                fmt.insert(fmt.len() - 1, f.clone()); // before the text, which is last
            }
        }
        fmt
    }))
}

/// The line an event is written as under the events' format `fmt`, without its line ending:
/// the source line when no field of it changed, else its fields with the unchanged ones as
/// the source spelled them.
pub fn event_line<'a>(e: &'a EventEntry, fmt: &[EventField]) -> Cow<'a, str> {
    written_line(e, fmt, e.format.as_deref().is_none_or(|f| f == fmt))
}

/// [`event_line`]; `as_read`: the source line is in `fmt`, so its fields are the event's.
fn written_line<'a>(e: &'a EventEntry, fmt: &[EventField], as_read: bool) -> Cow<'a, str> {
    let ev = &e.event;
    // the source line split once: (prefix "Dialogue: ", same kind, fields)
    let orig = e.orig.as_deref().filter(|_| as_read).and_then(|o| {
        let (k, p) = split_key(o)?;
        let same_kind = EventKind::from_key(k) == Some(ev.kind);
        Some((o, &o[..p], same_kind, split_fields(&o[p..], fmt.len()).0))
    });
    if let Some((o, _, true, fields)) = &orig
        && fmt.iter().zip(fields).all(|(f, v)| ev.field_matches(f, v))
    {
        return Cow::Borrowed(o);
    }
    let mut s = String::with_capacity(64 + ev.text.len());
    match &orig {
        Some((_, prefix, true, _)) => s.push_str(prefix),
        _ => {
            s.push_str(ev.kind.key());
            s.push_str(": ");
        }
    }
    for (i, f) in fmt.iter().enumerate() {
        if i > 0 {
            s.push(',');
        }
        match orig.as_ref().and_then(|(_, _, _, fields)| fields.get(i)) {
            // an unchanged field keeps its original spelling
            Some(old) if ev.field_matches(f, old) => s.push_str(old),
            _ => s.push_str(&ev.get_field(f)),
        }
    }
    Cow::Owned(s)
}

fn parse_style_line(line: &str, fmt: &[StyleField], version: AssVersion) -> Option<Style> {
    let (_, p) = split_key(line)?;
    let (fields, _) = split_fields(&line[p..], fmt.len());
    let mut st = Style::default();
    for (f, v) in fmt.iter().zip(fields) {
        st.set_field(f, v, version);
    }
    Some(st)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A script long enough for its event lines to be read on several threads comes out as one
    /// read on a single thread does: the same lines in the same order with ids in step, the
    /// comments between them where they were, a later Format line obeyed from its line on, and
    /// the warnings by line.
    #[test]
    fn many_event_lines_read_as_few_do() {
        let format =
            "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text";
        // what repeats: plain lines, a comment before one, a line short of fields, a line of no
        // known kind, a blank line
        let block = |k: usize| {
            format!(
                "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{{\\pos({k},2)}}line {k}, with a comma\r\n\
                 ; note {k}\r\n\
                 Comment: 1,0:00:02.00,0:00:03.00,Alt,actor,1,2,3,fx,{{=7}}c{k}\r\n\
                 Dialogue: 0,0:00:03.00\r\n\
                 Nonsense: {k}\r\n\
                 \r\n"
            )
        };
        let script = |blocks: usize| {
            let mut s =
                format!("[Script Info]\r\nScriptType: v4.00+\r\n\r\n[Events]\r\n{format}\r\n");
            for k in 0..blocks {
                s += &block(k);
                if k == blocks / 2 {
                    // from here on the text comes first
                    s += "Format: Text, Start, End, Style\r\nDialogue: swapped,0:00:09.00,0:00:10.00,Alt\r\n";
                }
            }
            s + "; the end\r\n\r\n[Aegisub Extradata]\r\nData: 7,k,ev\r\n"
        };
        let blocks = EVENTS_PER_THREAD; // three event lines each: several threads' worth
        let src = script(blocks);
        let (d, warnings) = Document::parse_with_warnings(&src);
        assert_eq!(d.to_ass_string(), src);
        let events = d.events();
        assert_eq!(events.len(), 3 * blocks + 1);
        assert!(events.windows(2).all(|w| w[1].id == w[0].id + 1));
        // each block as a script of that block alone reads it
        let mut at = 0;
        for k in [0, 1, blocks / 2, blocks / 2 + 1, blocks - 1] {
            let alone = Document::parse(&format!("[Events]\r\n{format}\r\n{}", block(k)));
            let first = 3 * k + usize::from(k > blocks / 2);
            assert!(first >= at);
            at = first;
            for (n, one) in alone.events().iter().enumerate() {
                let read = &events[first + n];
                // the block's first line has what the block before ended with before it
                if n > 0 {
                    assert_eq!(read.leading, one.leading, "block {k}, line {n}");
                }
                if k <= blocks / 2 {
                    assert_eq!(read.event, one.event, "block {k}, line {n}");
                } else {
                    // after the later Format line the first field is the text
                    assert_eq!(read.event.kind, one.event.kind);
                    assert_eq!(read.event.text, ["0", "1", "0"][n], "block {k}, line {n}");
                }
            }
        }
        let swapped = &events[3 * (blocks / 2) + 3].event;
        assert_eq!(
            (swapped.text.as_str(), swapped.style.as_str()),
            ("swapped", "Alt")
        );
        assert_eq!(events[1].event.extradata, [7]);
        let before = |e: &EventEntry| {
            e.leading
                .iter()
                .map(|l| l.text.to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(before(&events[3]), ["Nonsense: 0", ""]);
        assert_eq!(
            before(&events[3 * (blocks / 2) + 3]).last().unwrap(),
            "Format: Text, Start, End, Style"
        );
        // the warnings: by line, a short line and an unknown kind per block, as a short script has
        assert!(warnings.windows(2).all(|w| w[0].line <= w[1].line));
        let (_, few) = Document::parse_with_warnings(&script(2));
        let count = |w: &[ParseWarning], what: &str| {
            (w.iter().filter(|w| w.problem.to_string().contains(what))).count()
        };
        for (what, per_block) in [("fewer fields", 1), ("unknown line type", 1)] {
            assert_eq!(count(&few, what), 2 * per_block, "{what}: {few:?}");
            assert!(count(&warnings, what) >= blocks * per_block, "{what}");
        }
        assert_eq!(warnings[0], few[0]);
    }

    #[test]
    fn a_line_that_does_not_read_is_kept_and_told_of() {
        let src = "[Script Info]\nTitle: a\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize\n\
                   Style: Default,Arial,20\nStyle: Short\nStyl: Typo,Arial,20\n\n[Events]\n\
                   Format: Start, End, Style, Text\nDialogu: 0:00:01.00,0:00:02.00,Default,typo\n\
                   no key here\nDialogue: 0:00:01.00,0:00:02.00\n\
                   Dialogue: 0:00:03.00,0:00:04.00,Default,fine\n\n[Script Info]\nTitle: b\n";
        let (d, w) = Document::parse_with_warnings(src);
        let key = |key: &str, styles| Problem::UnknownKey {
            key: key.into(),
            styles,
        };
        assert_eq!(
            w.into_iter()
                .map(|w| (w.line, w.problem))
                .collect::<Vec<_>>(),
            [
                (7, Problem::Short { styles: true }),
                (8, key("Styl", true)),
                (12, key("Dialogu", false)),
                (13, Problem::NoKey { styles: false }),
                (14, Problem::Short { styles: false }),
                (17, Problem::SecondSection("[Script Info]".into())),
            ]
        );
        assert_eq!((d.event_count(), d.info("Title")), (2, Some("a")));
        assert_eq!(d.to_ass_string(), src);
    }

    /// Scripts put together by hand have a section twice: its lines are all read, as Aegisub and
    /// libass read them, and written back where they were when nothing stood between the two.
    #[test]
    fn a_section_twice_is_read_whole() {
        let events =
            "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";
        let line = |t: &str| format!("Dialogue: 0,0:00:01.00,0:00:02.00,B,,0,0,0,,{t}\n");
        let styles = "Format: Name, Fontname, Fontsize\n";
        let src = format!(
            "[Script Info]\nTitle: t\n\n[V4+ Styles]\n{styles}Style: A,Arial,20\n\n\
             [V4+ Styles]\n{styles}Style: B,Arial,30\n\n[Events]\n{events}{}\n; between\n\
             [Events]\nFormat: Start, End, Style, Text\nDialogue: 0:00:03.00,0:00:04.00,A,two, 2\n\n\
             [EVENTS]\nDialogue: 0:00:05.00,0:00:06.00,A,three\n",
            line("one")
        );
        let (mut d, warnings) = Document::parse_with_warnings(&src);
        assert_eq!(warnings, []);
        assert_eq!(d.to_ass_string(), src);
        let read: Vec<_> = (d.events().iter())
            .map(|e| {
                (
                    e.event.start.ms(),
                    e.event.style.as_str(),
                    e.event.text.as_str(),
                )
            })
            .collect();
        assert_eq!(
            read,
            [
                (1000, "B", "one"),
                (3000, "A", "two, 2"),
                (5000, "A", "three")
            ]
        );
        assert_eq!(d.style("B").map(|s| s.size), Some(30.0));
        assert!(d.events().windows(2).all(|w| w[1].id == w[0].id + 1));
        d.event_mut(2).unwrap().text = "3".into();
        assert_eq!(d.to_ass_string(), src.replace("A,three", "A,3"));

        // another section between: the lines join the first ones, the rest stays as it was
        let apart = format!(
            "[Events]\n{events}{}[Fonts]\nfontname: a_0.ttf\n!!!!\n\n[Events]\n{events}{}",
            line("one"),
            line("two")
        );
        let d = Document::parse(&apart);
        assert_eq!(d.event_count(), 2);
        let written = d.to_ass_string();
        assert!(
            written.ends_with("[Fonts]\nfontname: a_0.ttf\n!!!!\n\n"),
            "{written}"
        );
        let again = Document::parse(&written);
        assert_eq!(again.to_ass_string(), written);
        assert_eq!(again.event(1).unwrap().text, "two");
        // a header with nothing after it, first or second
        for s in [
            "[Events]\n[Events]\n",
            "[Events]\n; a\n[Events]\n; b\nFormat: Start, Text\nDialogue: 0:00:01.00,x\n",
        ] {
            assert_eq!(Document::parse(s).to_ass_string(), s);
        }
    }

    /// Lines of one format sorted among those of another, or given a value theirs has no field
    /// for: all are then written in the one format that has every field.
    #[test]
    fn lines_moved_past_a_format_line_keep_their_fields() {
        let full =
            "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";
        let short = "Format: Start, End, Style, Text\n";
        let late = "3,0:00:03.00,0:00:4.00,Default,Anna,11,12,13,fx,late, 1\n";
        let early = "0:00:01.00,0:00:02.00,Default,early, 2\n";
        let written = "0,0:00:01.00,0:00:02.00,Default,,0,0,0,,early, 2\n";
        let by_start = |src: &str| {
            let mut d = Document::parse(src);
            assert_eq!(d.to_ass_string(), src);
            crate::ops::sort_events(&mut d, crate::ops::SortKey::Start, None);
            d
        };
        let src =
            format!("[Events]\n{full}Dialogue: {late}; note\n[Events]\n{short}Dialogue: {early}");
        let mut d = by_start(&src);
        // the first format has all the fields: its own lines stay as they were spelled
        let sorted = format!("[Events]\n{full}; note\nDialogue: {written}Dialogue: {late}");
        assert_eq!(d.to_ass_string(), sorted);
        let events =
            |d: &Document| -> Vec<Event> { d.events().iter().map(|e| e.event.clone()).collect() };
        assert_eq!(events(&Document::parse(&sorted)), events(&d));
        // with the line that had the Format line before it gone, the fields are known all the same
        let line3 = "Dialogue: 0:00:00.50,0:00:02.00,Default,first\n";
        d = by_start(&format!("{src}{line3}"));
        d.remove_event(1);
        assert_eq!(events(&Document::parse(&d.to_ass_string())), events(&d));

        // the short format first: the lines are written in the later one
        let src = format!("[Events]\n{short}Dialogue: {early}{full}Dialogue: {late}");
        let mut d = Document::parse(&src);
        assert_eq!(d.to_ass_string(), src);
        d.event_mut(0).unwrap().text = "changed".into();
        assert_eq!(d.to_ass_string(), src.replace("early, 2", "changed"));
        d.event_mut(0).unwrap().actor = "Bob".into();
        let out = d.to_ass_string();
        assert!(out.starts_with(&format!("[Events]\n{full}")), "{out}");
        assert_eq!(out.matches("Format:").count(), 1);
        assert_eq!(events(&Document::parse(&out)), events(&d));

        // no format has all: one that does is written, with the text last
        let odd = "Format: Start, End, Mood, Text\n";
        let src = format!(
            "[Events]\n{short}Dialogue: 0:00:03.00,0:00:04.00,B,b\n{odd}Dialogue: 0:00:01.00,0:00:02.00,sad,a"
        );
        let d = by_start(&src);
        let out = d.to_ass_string();
        assert!(
            out.contains("Effect, Mood, Text\nDialogue: 0,0:00:01.00,0:00:02.00,,,0,0,0,,sad,a\n")
        );
        let mut back = events(&Document::parse(&out));
        back[1].extra.clear(); // an empty Mood, where the line had none
        assert_eq!(back, events(&d));
    }

    /// A value for a field the only `Format:` line does not have makes the line whole.
    #[test]
    fn a_field_the_format_lacks_is_written_once_a_line_has_it() {
        let src = "[Events]\nFormat: Start, End, Style, Text\nDialogue: 0:00:01.00,0:00:2.00,Default,a, b\n";
        let mut d = Document::parse(src);
        d.event_mut(0).unwrap().text = "a, c".into();
        assert_eq!(d.to_ass_string(), src.replace("a, b", "a, c"));
        d.event_mut(0).unwrap().actor = "Bob".into();
        let out = d.to_ass_string();
        assert_eq!(out.matches("Format:").count(), 1, "{out}");
        let back = Document::parse(&out);
        assert_eq!(back.event(0).unwrap().actor, "Bob");
        assert_eq!(back.event(0).unwrap().text, "a, c");
        assert_eq!(back.event(0).unwrap().end.ms(), 2000);
    }

    #[test]
    fn a_style_is_found_without_its_case() {
        let mut d = Document::new();
        assert_eq!(d.style_index("dEFAULT"), Some(0));
        let named = |name: &str| Style {
            name: name.into(),
            ..Default::default()
        };
        d.add_style(named("ŻÓŁW"));
        assert_eq!(d.style_index("żółw"), Some(1));
        // a style of that very name comes first
        d.add_style(named("DEFAULT"));
        assert_eq!(d.style_index("Default"), Some(0));
        assert_eq!(d.style_index("default"), Some(2));
        assert_eq!(d.style_index("Defaul"), None);
    }

    /// A line's extradata ids are read off its text and written back before it; a line nothing
    /// changed is written as the file had it.
    #[test]
    fn extradata_ids_round_trip() {
        let line = |kind: &str, text: &str| {
            format!("{kind}: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{text}\n")
        };
        let src = format!(
            "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n{}{}{}\n[Aegisub Extradata]\nData: 3,k,ev\n",
            line("Dialogue", "{=007=12}{\\an8}one"),
            line("Comment", "{=3}two"),
            line("Dialogue", "{=x}three")
        );
        let mut d = Document::parse(&src);
        let read: Vec<(Vec<u32>, &str)> = (d.events().iter())
            .map(|e| (e.event.extradata.clone(), e.event.text.as_str()))
            .collect();
        assert_eq!(
            read,
            [
                (vec![7, 12], "{\\an8}one"),
                (vec![3], "two"),
                (vec![], "{=x}three")
            ]
        );
        assert_eq!(d.to_ass_string(), src);
        d.event_mut(0).unwrap().text = "ONE".into();
        d.event_mut(1).unwrap().extradata.clear();
        let written = (src.replace("{=007=12}{\\an8}one", "{=7=12}ONE")).replace("{=3}two", "two");
        assert_eq!(d.to_ass_string(), written);
    }

    #[test]
    fn reorder_styles_keeps_comments_and_eof() {
        let fmt = "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding";
        let st = |n: &str| {
            format!(
                "Style: {n},Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1"
            )
        };
        let src = format!(
            "[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\n{fmt}\n{}\n; about B\n{}\n{}",
            st("A"),
            st("B"),
            st("C")
        );
        let mut d = Document::parse(&src);
        assert!(!d.reorder_styles(&[0, 0, 1]));
        assert!(!d.reorder_styles(&[0, 1]));
        assert!(d.reorder_styles(&[2, 1, 0]));
        let names: Vec<_> = d.styles().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["C", "B", "A"]);
        let out = d.to_ass_string();
        assert!(
            out.contains(&format!("{}\n; about B\n{}\n{}", st("C"), st("B"), st("A"))),
            "{out}"
        );
        assert!(!out.ends_with('\n'));
    }
}
