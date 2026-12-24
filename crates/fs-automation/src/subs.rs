//! The Automation 4 subtitles object (Aegisub `auto4_lua_assfile.cpp`):
//! a flat 1-based vector `[info..., styles..., events...]` over the document.
//! Untouched lines keep their original entries, so committing writes them
//! back byte for byte.
//!
//! A line is a 24-byte handle to shared data, and the vector is a gap buffer
//! that follows the script's edits: deleting or inserting where the script
//! works costs O(1) on any file size, and an undo point copies no lines.

use fs_core::ass::{InfoEntry, Section, SectionBody, SectionKind, StyleEntry};
use fs_core::extradata::{data_line, inline_decode};
use fs_core::model::{EventKind, fmt_f64};
use fs_core::text::RawLine;
use fs_core::{Color, Document, Event, EventEntry, Style, Time};
use mlua::{IntoLuaMulti, Lua, MultiValue, Table, UserData, UserDataMethods, Value};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::{Arc, Mutex};

/// `[Script Info]` keys Aegisub keeps as project properties instead of
/// exposing them as info lines.
const HIDDEN_INFO: &[&str] = &[
    "Automation Scripts",
    "Export Filters",
    "Export Encoding",
    "Last Style Storage",
    "Audio File",
    "Audio URI",
    "Video File",
    "Timecodes File",
    "Keyframes File",
    "Video Zoom Percent",
    "Aegisub Video Zoom Percent",
    "Scroll Position",
    "Aegisub Scroll Position",
    "Active Line",
    "Aegisub Active Line",
    "Video Position",
    "Aegisub Video Position",
    "Video AR Mode",
    "Video AR Value",
    "Collisions",
];

/// The keys are matched as written, as Aegisub's parser does: "video file" in another case is
/// an info line like any other.
fn hidden_info(key: &str) -> bool {
    HIDDEN_INFO.contains(&key) || key.starts_with("Automation Settings ")
}

/// A dialogue line as a script sees it, and the extradata ids it carries: those of the
/// file's that the file has entries for, or the ones the script's `extra` table stands for.
/// The event's own ids ([`Event::extradata`]) are empty here.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LuaEvent {
    pub event: Event,
    pub extra: Vec<u32>,
}

#[derive(Debug)]
pub(crate) struct InfoLine {
    pub key: String,
    pub value: String,
    pub base: Option<InfoEntry>,
}

/// A line of the subtitles vector: the entry it came from (written back as it
/// was while unchanged) and what the script made of it.
#[derive(Clone, Debug)]
pub(crate) enum Line {
    Info(Arc<InfoLine>),
    Style {
        base: Option<Arc<StyleEntry>>,
        style: Option<Arc<Style>>,
    },
    Event {
        base: Option<Arc<EventEntry>>,
        event: Option<Arc<LuaEvent>>,
    },
}

impl Line {
    fn class(&self) -> u8 {
        match self {
            Line::Info(_) => 0,
            Line::Style { .. } => 1,
            Line::Event { .. } => 2,
        }
    }
    pub fn is_event(&self) -> bool {
        matches!(self, Line::Event { .. })
    }
}

/// The lines as a gap buffer: `front` holds lines `0..front.len()`, `back`
/// the rest in reverse, so the gap sits where the script last inserted or
/// deleted. Scripts walk the file and edit as they go (kara-templater deletes
/// its fx lines one by one), which then never moves the rest of the file.
#[derive(Default)]
pub(crate) struct Lines {
    front: Vec<Line>,
    back: Vec<Line>,
}

impl Lines {
    pub fn len(&self) -> usize {
        self.front.len() + self.back.len()
    }

    pub fn get(&self, i: usize) -> Option<&Line> {
        match i.checked_sub(self.front.len()) {
            None => self.front.get(i),
            Some(j) => self.back.len().checked_sub(j + 1).map(|k| &self.back[k]),
        }
    }

    fn get_mut(&mut self, i: usize) -> Option<&mut Line> {
        match i.checked_sub(self.front.len()) {
            None => self.front.get_mut(i),
            Some(j) => (self.back.len().checked_sub(j + 1)).map(|k| &mut self.back[k]),
        }
    }

    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &Line> {
        self.front.iter().chain(self.back.iter().rev())
    }

    fn iter_mut(&mut self) -> impl Iterator<Item = &mut Line> {
        self.front.iter_mut().chain(self.back.iter_mut().rev())
    }

    /// Moves the gap to `at` (`0..=len`).
    fn gap(&mut self, at: usize) {
        let f = self.front.len();
        if at < f {
            self.back.extend(self.front.drain(at..).rev());
        } else if at > f {
            let k = self.back.len() - (at - f).min(self.back.len());
            self.front.extend(self.back.drain(k..).rev());
        }
    }

    fn insert(&mut self, at: usize, lines: impl IntoIterator<Item = Line>) {
        self.gap(at);
        self.front.extend(lines);
    }

    /// Removes `n` lines from `at`; returns their classes.
    fn remove(&mut self, at: usize, n: usize) -> Vec<u8> {
        self.gap(at);
        let k = self.back.len() - n.min(self.back.len());
        self.back.drain(k..).map(|l| l.class()).collect()
    }

    /// Removes the lines at sorted, distinct indices in one pass.
    fn remove_sorted(&mut self, ids: &[usize]) -> Vec<u8> {
        match ids {
            [] => Vec::new(),
            [first, ..] if ids[ids.len() - 1] - first + 1 == ids.len() => {
                self.remove(*first, ids.len())
            }
            _ => {
                let old = std::mem::take(self);
                let mut gone = ids.iter().copied().peekable();
                let mut classes = Vec::with_capacity(ids.len());
                self.front.reserve(old.len() - ids.len());
                for (k, l) in old.take_all().enumerate() {
                    if gone.next_if_eq(&k).is_some() {
                        classes.push(l.class());
                    } else {
                        self.front.push(l);
                    }
                }
                classes
            }
        }
    }

    fn take_all(self) -> impl Iterator<Item = Line> {
        self.front.into_iter().chain(self.back.into_iter().rev())
    }
}

impl FromIterator<Line> for Lines {
    fn from_iter<I: IntoIterator<Item = Line>>(it: I) -> Self {
        Lines {
            front: it.into_iter().collect(),
            back: Vec::new(),
        }
    }
}

// ---- Aegisub extradata ---------------------------------------------------------

/// Aegisub's `inline_string_encode`, of a text.
fn inline_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if (c as u32) < 32 || matches!(c, '#' | ',' | ':' | '|') {
            out.push_str(&format!("#{:02X}", c as u32));
        } else {
            out.push(c);
        }
    }
    out
}

/// The name of an entry, which has no other form than the text one: a byte that is no part of a
/// letter is written as its number too.
fn encode_key(key: &[u8]) -> String {
    let mut out = String::with_capacity(key.len());
    for part in key.utf8_chunks() {
        out.push_str(&inline_encode(part.valid()));
        for b in part.invalid() {
            let _ = write!(out, "#{b:02X}");
        }
    }
    out
}

/// A value with the letter that says how it is written: `e` and the text, or `u` and Aegisub's
/// UUEncode when that is the shorter (its `WriteExtradata`), or when the value is no text, which
/// the file could not hold as it is.
fn encode_value(value: &[u8]) -> String {
    if let Ok(text) = std::str::from_utf8(value) {
        let text = inline_encode(text);
        if 4 * value.len() >= 3 * text.len() {
            return format!("e{text}");
        }
    }
    let mut out = String::from("u");
    out.extend(fs_core::attachments::uuencode(value));
    out
}

fn uu_decode(s: &str) -> Vec<u8> {
    let b: Vec<u8> = s.bytes().filter(|c| !matches!(c, b'\r' | b'\n')).collect();
    let mut out = Vec::new();
    let mut pos = 0;
    while pos + 1 < b.len() {
        let n = (b.len() - pos).min(4);
        let mut src = [0u8; 4];
        for i in 0..n {
            src[i] = b[pos + i].wrapping_sub(33);
        }
        out.push(src[0] << 2 | src[1] >> 4);
        if n > 2 {
            out.push((src[1] & 0xF) << 4 | src[2] >> 2);
        }
        if n > 3 {
            out.push((src[2] & 0x3) << 6 | src[3]);
        }
        pos += 4;
    }
    out
}

/// The key and the value of an extradata entry: any bytes, as Lua strings are.
type KeyValue = (Vec<u8>, Vec<u8>);

/// `(id, (key, value))` of `[Aegisub Extradata]`, in file order.
fn extradata(doc: &Document) -> Vec<(u32, KeyValue)> {
    let mut out = Vec::new();
    for l in doc.raw_section(SectionKind::Extradata).unwrap_or(&[]) {
        let Some((id, key, val)) = data_line(&l.text) else {
            continue;
        };
        let value = match val.split_at_checked(1) {
            Some(("u", v)) => uu_decode(v),
            Some(("e", v)) => inline_decode(v),
            _ => inline_decode(val),
        };
        out.push((id, (inline_decode(key), value)));
    }
    out
}

/// The file's extradata and the ids handed out during the run (Aegisub's
/// `AssFile::AddExtradata`: an equal key and value reuses its id).
#[derive(Default)]
pub(crate) struct Extra {
    by_id: HashMap<u32, KeyValue>,
    ids: HashMap<KeyValue, u32>,
    next: u32,
    /// Ids handed out since the last commit, not in `[Aegisub Extradata]` yet.
    unwritten: Vec<u32>,
}

impl Extra {
    fn of(doc: &Document) -> Extra {
        let mut x = Extra::default();
        for (id, kv) in extradata(doc) {
            x.next = x.next.max(id.saturating_add(1));
            x.ids.entry(kv.clone()).or_insert(id);
            x.by_id.insert(id, kv);
        }
        x
    }

    fn id(&mut self, key: Vec<u8>, value: Vec<u8>) -> u32 {
        let kv = (key, value);
        if let Some(&id) = self.ids.get(&kv) {
            return id;
        }
        let id = self.next;
        self.next += 1;
        self.by_id.insert(id, kv.clone());
        self.ids.insert(kv, id);
        self.unwritten.push(id);
        id
    }
}

/// A file's line as a script would give it back: only the extradata the file has.
fn lua_event(e: &Event, extra: &Extra) -> LuaEvent {
    let mut event = e.clone();
    let mut ids = std::mem::take(&mut event.extradata);
    ids.retain(|i| extra.by_id.contains_key(i));
    ids.sort_unstable();
    ids.dedup();
    // the times a script reads are whole centiseconds ([`event_table`])
    (event.start, event.end) = (e.start.round_cs(), e.end.round_cs());
    LuaEvent { event, extra: ids }
}

// ---- subtitles state -----------------------------------------------------------

pub(crate) struct State {
    /// The document as last committed (the run's input before any undo point).
    pub doc: Document,
    extra: Extra,
    pub lines: Lines,
    can_modify: bool,
    can_set_undo: bool,
    /// Changed since the last undo point.
    pub modified: bool,
    pub any_modified: bool,
    info_touched: bool,
    /// Aegisub reads it from the file as it was when the run started.
    resolution: (i32, i32),
    pub undo_points: Vec<(String, Document)>,
}

impl State {
    pub fn new(doc: &Document, can_modify: bool, can_set_undo: bool) -> State {
        let mut lines = Vec::with_capacity(doc.events().len() + 64);
        if let Some(info) = doc.info_section() {
            for e in &info.entries {
                if !hidden_info(&e.key) {
                    lines.push(Line::Info(Arc::new(InfoLine {
                        key: e.key.clone(),
                        value: e.value.clone(),
                        base: Some(e.clone()),
                    })));
                }
            }
        }
        if let Some(st) = doc.styles_section() {
            lines.extend(st.entries.iter().map(|e| Line::Style {
                base: Some(e.clone()),
                style: None,
            }));
        }
        lines.extend(doc.events().iter().map(|e| Line::Event {
            base: Some(e.clone()),
            event: None,
        }));
        State {
            doc: doc.clone(),
            extra: Extra::of(doc),
            lines: Lines {
                front: lines,
                back: Vec::new(),
            },
            can_modify,
            can_set_undo,
            modified: false,
            any_modified: false,
            info_touched: false,
            resolution: doc.play_res(),
            undo_points: Vec::new(),
        }
    }

    pub fn first_event_index(&self) -> usize {
        self.lines
            .iter()
            .position(Line::is_event)
            .unwrap_or(self.lines.len())
    }

    fn touch(&mut self, class: u8) {
        self.modified = true;
        self.any_modified = true;
        if class == 0 {
            self.info_touched = true;
        }
    }

    /// The document of the lines as they are now; the lines then stand for
    /// its entries, so the next commit only builds what changed after this.
    pub fn commit(&mut self) -> Document {
        let doc = self.build();
        let mut entries = doc.events().iter();
        for l in self.lines.iter_mut() {
            if let Line::Event { base, event } = l {
                let entry = entries.next().expect("an entry per event line");
                if event.is_some() {
                    (*base, *event) = (Some(entry.clone()), None);
                }
            }
        }
        self.doc = doc.clone();
        self.modified = false;
        doc
    }

    fn build(&mut self) -> Document {
        let mut doc = self.doc.clone();
        let le = doc.default_ending;

        if self.info_touched {
            let mut entries: Vec<InfoEntry> = Vec::new();
            for l in self.lines.iter() {
                if let Line::Info(i) = l {
                    entries.push(match &i.base {
                        Some(b) if b.key == i.key && b.value == i.value => b.clone(),
                        Some(b) => InfoEntry {
                            key: i.key.clone(),
                            value: i.value.clone(),
                            orig: None,
                            ..b.clone()
                        },
                        None => InfoEntry {
                            leading: Vec::new(),
                            key: i.key.clone(),
                            value: i.value.clone(),
                            orig: None,
                            ending: le,
                        },
                    });
                }
            }
            match doc
                .sections
                .iter()
                .position(|s| s.kind == SectionKind::ScriptInfo)
            {
                Some(i) => {
                    if let SectionBody::Info(info) = &mut Arc::make_mut(&mut doc.sections[i]).body {
                        // shortcut: project-property keys move after the visible ones
                        // when a script edits [Script Info]; harmless for readers.
                        let hidden: Vec<InfoEntry> = info
                            .entries
                            .drain(..)
                            .filter(|e| hidden_info(&e.key))
                            .collect();
                        info.entries = entries;
                        info.entries.extend(hidden);
                    }
                }
                None => {
                    for e in entries {
                        doc.set_info(&e.key, &e.value);
                    }
                }
            }
        }

        let styles: Vec<Arc<StyleEntry>> = (self.lines.iter())
            .filter_map(|l| match l {
                Line::Style { base, style } => Some(match (base, style) {
                    (Some(b), None) => b.clone(),
                    (Some(b), Some(s)) if b.style == **s => b.clone(),
                    (Some(b), Some(s)) => Arc::new(StyleEntry {
                        leading: b.leading.clone(),
                        style: (**s).clone(),
                        orig: None,
                        ending: b.ending,
                    }),
                    (None, s) => Arc::new(StyleEntry {
                        leading: Vec::new(),
                        style: s.as_deref().cloned().unwrap_or_default(),
                        orig: None,
                        ending: le,
                    }),
                }),
                _ => None,
            })
            .collect();
        if !styles.is_empty() || doc.styles_section().is_some() {
            doc.ensure_styles().entries = styles;
        }

        let mut events: Vec<Arc<EventEntry>> = Vec::with_capacity(self.lines.len());
        for l in self.lines.iter() {
            let Line::Event { base, event } = l else {
                continue;
            };
            let Some(le_ev) = event else {
                events.push(base.clone().expect("event line without data"));
                continue;
            };
            if let Some(b) = base
                && lua_event(&b.event, &self.extra) == **le_ev
            {
                events.push(b.clone());
                continue;
            }
            let mut ev = le_ev.event.clone();
            ev.extradata.clone_from(&le_ev.extra);
            events.push(match base {
                Some(b) => Arc::new(EventEntry {
                    id: b.id,
                    leading: b.leading.clone(),
                    event: ev,
                    orig: None,
                    format: None,
                    ending: b.ending,
                }),
                None => doc.new_entry(ev),
            });
        }
        if !events.is_empty() || doc.events_section().is_some() {
            doc.ensure_events().entries = events;
        }

        let unwritten = std::mem::take(&mut self.extra.unwritten);
        if !unwritten.is_empty() {
            let i = match doc
                .sections
                .iter()
                .position(|s| s.kind == SectionKind::Extradata)
            {
                Some(i) => i,
                None => {
                    doc.sections.push(Arc::new(Section {
                        kind: SectionKind::Extradata,
                        header: RawLine::new("[Aegisub Extradata]", le),
                        body: SectionBody::Raw(Vec::new()),
                    }));
                    doc.sections.len() - 1
                }
            };
            if let SectionBody::Raw(l) = &mut Arc::make_mut(&mut doc.sections[i]).body {
                // keep a trailing blank line last
                let at = l
                    .iter()
                    .rposition(|r| !r.text.trim().is_empty())
                    .map_or(0, |p| p + 1);
                let data = unwritten.iter().map(|id| {
                    let (k, v) = &self.extra.by_id[id];
                    let text = format!("Data: {id},{},{}", encode_key(k), encode_value(v));
                    RawLine::new(text, le)
                });
                l.splice(at..at, data);
            }
        }
        doc
    }
}

// ---- Lua <-> line tables --------------------------------------------------------

type Res<T> = std::result::Result<T, String>;

fn ass_color(c: Color) -> String {
    format!("{}&", c.to_style_string())
}

/// agi::Color parsing (style colours and dialog values), as the grammar in Aegisub's
/// `libaegisub/common/parser.cpp` reads it. The CSS forms first, from the start of the string
/// and with whatever follows ignored: `rgb(r, g, b)`, `rgba(r, g, b, a)`, `#RRGGBB` (so
/// `#RRGGBBAA` is its colour without the alpha) and `#RGB`. Then the ASS forms, which must be
/// all of the string but for blanks after them: a decimal number that fits an `int` (SSA; "-1"
/// is opaque white), else an optional `&`, an optional `H`, eight or six hex digits and an
/// optional `&`. A string that starts with digits is taken as the number, so `00FF00` is not
/// a colour while `&H00FF00&` and `FF00FF` are. Anything else is black, and no white space
/// may come first.
pub(crate) fn parse_color(s: &str) -> Color {
    css_form_color(s).unwrap_or_else(|| ass_form_color(s))
}

fn css_form_color(s: &str) -> Option<Color> {
    let blanks = |r: &mut &str| *r = r.trim_start_matches([' ', '\t']);
    // one to three digits that fit a byte
    let component = |r: &mut &str| {
        let n = r.bytes().take(3).take_while(u8::is_ascii_digit).count();
        let v = r[..n].parse::<u8>().ok()?;
        *r = &r[n..];
        Some(v)
    };
    let list = |mut r: &str, n: usize| {
        let mut v = [0u8; 4];
        blanks(&mut r);
        for (k, slot) in v.iter_mut().enumerate().take(n) {
            if k > 0 {
                blanks(&mut r);
                r = r.strip_prefix(',')?;
                blanks(&mut r);
            }
            *slot = component(&mut r)?;
        }
        blanks(&mut r);
        r.starts_with(')')
            .then_some(Color::rgba(v[0], v[1], v[2], v[3]))
    };
    if let Some(c) = s.strip_prefix("rgb(").and_then(|r| list(r, 3)) {
        return Some(c);
    }
    if let Some(c) = s.strip_prefix("rgba(").and_then(|r| list(r, 4)) {
        return Some(c);
    }
    let hex = s.strip_prefix('#')?.as_bytes();
    let digit = |i: usize| {
        hex.get(i)
            .and_then(|b| (*b as char).to_digit(16))
            .map(|d| d as u8)
    };
    if let (Some(a), Some(b), Some(c), Some(d), Some(e), Some(f)) =
        (digit(0), digit(1), digit(2), digit(3), digit(4), digit(5))
    {
        return Some(Color::rgb(a << 4 | b, c << 4 | d, e << 4 | f));
    }
    match (digit(0), digit(1), digit(2)) {
        (Some(r), Some(g), Some(b)) => Some(Color::rgb(r * 17, g * 17, b * 17)),
        _ => None,
    }
}

fn ass_form_color(s: &str) -> Color {
    let ends = |rest: &str| rest.bytes().all(|b| matches!(b, b' ' | b'\t'));
    let b = s.as_bytes();
    let sign = usize::from(matches!(b.first(), Some(b'+' | b'-')));
    let digits = b[sign..].iter().take_while(|c| c.is_ascii_digit()).count();
    // a number too large for an int is not one: the hex forms are tried
    if digits > 0
        && let Ok(v) = s[..sign + digits].parse::<i32>()
    {
        return if ends(&s[sign + digits..]) {
            Color::from_abgr(v as u32)
        } else {
            Color::default()
        };
    }
    let r = s.strip_prefix('&').unwrap_or(s);
    let r = r.strip_prefix(['H', 'h']).unwrap_or(r);
    for n in [8, 6] {
        if r.len() >= n && r.as_bytes()[..n].iter().all(u8::is_ascii_hexdigit) {
            let rest = &r[n..];
            return match u32::from_str_radix(&r[..n], 16) {
                Ok(v) if ends(rest.strip_prefix('&').unwrap_or(rest)) => Color::from_abgr(v),
                _ => Color::default(),
            };
        }
    }
    Color::default()
}

fn field_err(f: &str, class: &str, ty: &str) -> String {
    format!("Invalid or missing field '{f}' in '{class}' class subtitle line (expected {ty})")
}

// The fields are read as Aegisub's lua_getfield does (a line table may take them from its
// metatable) and coerced like lua_tostring / lua_tonumber: 0.1 + 0.2 is "0.3", "12" is 12.

fn get_str(t: &Table, f: &str, class: &str) -> Res<String> {
    match t.get::<Option<mlua::LuaString>>(f) {
        Ok(Some(s)) => Ok(s.to_string_lossy()),
        _ => Err(field_err(f, class, "string")),
    }
}

fn get_num(t: &Table, f: &str, class: &str) -> Res<f64> {
    match t.get::<Option<f64>>(f) {
        Ok(Some(n)) => Ok(n),
        // "string" for a number too: the word Aegisub's get_field gives every field it reads
        _ => Err(field_err(f, class, "string")),
    }
}

fn get_int(t: &Table, f: &str, class: &str) -> Res<i64> {
    get_num(t, f, class).map(|n| n.trunc() as i64)
}

fn get_bool(t: &Table, f: &str, class: &str) -> Res<bool> {
    match t.get::<Value>(f) {
        Ok(Value::Boolean(b)) => Ok(b),
        _ => Err(field_err(f, class, "boolean")),
    }
}

/// Aegisub's `append_unsafe_str`: a comma would end the field early.
fn push_field(out: &mut String, v: &str) {
    out.extend(v.chars().map(|c| if c == ',' { ';' } else { c }));
    out.push(',');
}

fn style_raw(s: &Style) -> String {
    let mut out = String::with_capacity(128);
    out.push_str("Style: ");
    push_field(&mut out, &s.name);
    push_field(&mut out, &s.font);
    let _ = write!(
        out,
        "{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{}",
        fmt_f64(s.size),
        s.primary.to_style_string(),
        s.secondary.to_style_string(),
        s.outline_color.to_style_string(),
        s.back.to_style_string(),
        if s.is_bold() { -1 } else { 0 },
        if s.italic { -1 } else { 0 },
        if s.underline { -1 } else { 0 },
        if s.strikeout { -1 } else { 0 },
        fmt_f64(s.scale_x),
        fmt_f64(s.scale_y),
        fmt_f64(s.spacing),
        fmt_f64(s.angle),
        s.border_style,
        fmt_f64(s.outline),
        fmt_f64(s.shadow),
        s.alignment,
        s.margin_l,
        s.margin_r,
        s.margin_v,
        s.encoding
    );
    out
}

/// Aegisub's `AssDialogue::GetEntryData`, with the line's extradata ids.
fn event_raw(e: &Event, text: &str, ids: &[u32]) -> String {
    let mut s = String::with_capacity(64 + e.style.len() + e.actor.len() + text.len());
    let _ = write!(
        s,
        "{}: {},{},{},",
        e.kind.key(),
        e.layer,
        e.start.clamp_ass().to_ass(),
        e.end.clamp_ass().to_ass()
    );
    push_field(&mut s, &e.style);
    push_field(&mut s, &e.actor);
    let _ = write!(s, "{},{},{},", e.margin_l, e.margin_r, e.margin_v);
    push_field(&mut s, &e.effect);
    if !ids.is_empty() {
        s.push('{');
        for id in ids {
            let _ = write!(s, "={id}");
        }
        s.push('}');
    }
    s.extend(text.chars().filter(|c| !matches!(c, '\r' | '\n')));
    s
}

pub(crate) fn style_table(lua: &Lua, s: &Style) -> mlua::Result<Table> {
    let t = lua.create_table_with_capacity(0, 28)?;
    t.set("class", "style")?;
    t.set("section", "[V4+ Styles]")?;
    t.set("raw", style_raw(s))?;
    t.set("name", s.name.as_str())?;
    t.set("fontname", s.font.as_str())?;
    t.set("fontsize", s.size)?;
    t.set("color1", ass_color(s.primary))?;
    t.set("color2", ass_color(s.secondary))?;
    t.set("color3", ass_color(s.outline_color))?;
    t.set("color4", ass_color(s.back))?;
    t.set("bold", s.is_bold())?;
    t.set("italic", s.italic)?;
    t.set("underline", s.underline)?;
    t.set("strikeout", s.strikeout)?;
    t.set("scale_x", s.scale_x)?;
    t.set("scale_y", s.scale_y)?;
    t.set("spacing", s.spacing)?;
    t.set("angle", s.angle)?;
    t.set("borderstyle", s.border_style)?;
    t.set("outline", s.outline)?;
    t.set("shadow", s.shadow)?;
    t.set("align", s.alignment)?;
    t.set("margin_l", s.margin_l)?;
    t.set("margin_r", s.margin_r)?;
    t.set("margin_t", s.margin_v)?;
    t.set("margin_b", s.margin_v)?;
    t.set("encoding", s.encoding)?;
    t.set("relative_to", 2)?;
    Ok(t)
}

/// The table of a dialogue line, built from the event in place: reading
/// `subs[i]` of an untouched line copies nothing but the Lua strings.
fn event_table(lua: &Lua, ev: &Event, text: &str, ids: &[u32], x: &Extra) -> mlua::Result<Table> {
    let t = lua.create_table_with_capacity(0, 17)?;
    t.set("class", "dialogue")?;
    t.set("section", "[Events]")?;
    t.set("comment", ev.is_comment())?;
    t.set("layer", ev.layer)?;
    // Aegisub's `agi::Time` reads as milliseconds rounded to the centisecond ASS holds
    t.set("start_time", ev.start.round_cs().0)?;
    t.set("end_time", ev.end.round_cs().0)?;
    t.set("style", ev.style.as_str())?;
    t.set("actor", ev.actor.as_str())?;
    t.set("margin_l", ev.margin_l)?;
    t.set("margin_r", ev.margin_r)?;
    t.set("margin_t", ev.margin_v)?;
    t.set("margin_b", ev.margin_v)?;
    t.set("effect", ev.effect.as_str())?;
    t.set("text", text)?;
    let extra = lua.create_table()?;
    for (k, v) in ids.iter().filter_map(|i| x.by_id.get(i)) {
        extra.set(lua.create_string(k)?, lua.create_string(v)?)?;
    }
    t.set("extra", extra)?;
    t.set("raw", event_raw(ev, text, ids))?;
    Ok(t)
}

fn line_table(lua: &Lua, st: &State, l: &Line) -> mlua::Result<Table> {
    match l {
        Line::Info(i) => {
            let t = lua.create_table_with_capacity(0, 5)?;
            t.set("class", "info")?;
            t.set("section", "[Script Info]")?;
            t.set("key", i.key.as_str())?;
            t.set("value", i.value.as_str())?;
            t.set("raw", format!("{}: {}", i.key, i.value))?;
            Ok(t)
        }
        Line::Style { base, style } => {
            let s = style
                .as_deref()
                .unwrap_or_else(|| &base.as_ref().unwrap().style);
            style_table(lua, s)
        }
        Line::Event { base, event } => match event {
            Some(e) => event_table(lua, &e.event, &e.event.text, &e.extra, &st.extra),
            None => {
                let ev = &base.as_ref().unwrap().event;
                event_table(lua, ev, &ev.text, &ev.extradata, &st.extra)
            }
        },
    }
}

/// What the size of `text` in the style of the table depends on: the fields
/// [`extents`](crate::extents) uses, as bytes. None when one is missing or of another type.
pub(crate) fn extents_key(t: &Table, text: &str) -> Option<Vec<u8>> {
    let mut key = Vec::with_capacity(96 + text.len());
    for f in ["fontsize", "scale_x", "scale_y", "spacing", "encoding"] {
        key.extend(t.get::<Option<f64>>(f).ok()??.to_bits().to_ne_bytes());
    }
    for f in ["bold", "italic", "underline", "strikeout"] {
        let Ok(Value::Boolean(on)) = t.get(f) else {
            return None;
        };
        key.push(on.into());
    }
    let font = t.get::<Option<mlua::LuaString>>("fontname").ok()??;
    key.extend(&*font.as_bytes());
    key.push(0);
    key.extend(text.as_bytes());
    Some(key)
}

/// Lua table → style (the `class` was already checked). `base` supplies
/// fields Aegisub doesn't expose (explicit weights, v4++ MarginB, …).
pub(crate) fn table_style(t: &Table, base: Option<&Style>) -> Res<Style> {
    let c = "style";
    let mut s = base.cloned().unwrap_or_default();
    // Aegisub's AssStyle::UpdateData: a comma would end the field in the file
    s.name = get_str(t, "name", c)?.replace(',', ";");
    s.font = get_str(t, "fontname", c)?.replace(',', ";");
    s.size = get_num(t, "fontsize", c)?;
    s.primary = parse_color(&get_str(t, "color1", c)?);
    s.secondary = parse_color(&get_str(t, "color2", c)?);
    s.outline_color = parse_color(&get_str(t, "color3", c)?);
    s.back = parse_color(&get_str(t, "color4", c)?);
    let bold = get_bool(t, "bold", c)?;
    if bold != s.is_bold() {
        s.bold = if bold { -1 } else { 0 };
    }
    s.italic = get_bool(t, "italic", c)?;
    s.underline = get_bool(t, "underline", c)?;
    s.strikeout = get_bool(t, "strikeout", c)?;
    s.scale_x = get_num(t, "scale_x", c)?;
    s.scale_y = get_num(t, "scale_y", c)?;
    s.spacing = get_num(t, "spacing", c)?;
    s.angle = get_num(t, "angle", c)?;
    s.border_style = get_int(t, "borderstyle", c)? as i32;
    s.outline = get_num(t, "outline", c)?;
    s.shadow = get_num(t, "shadow", c)?;
    s.alignment = get_int(t, "align", c)?.clamp(1, 9) as u8;
    s.margin_l = get_int(t, "margin_l", c)? as i32;
    s.margin_r = get_int(t, "margin_r", c)? as i32;
    let mv = get_int(t, "margin_t", c)? as i32;
    if mv != s.margin_v {
        s.margin_b = mv;
    }
    s.margin_v = mv;
    s.encoding = get_int(t, "encoding", c)? as i32;
    Ok(s)
}

fn table_event(t: &Table, base: Option<&Event>, x: &mut ExtraId) -> Res<LuaEvent> {
    let c = "dialogue";
    let mut e = base.cloned().unwrap_or_default();
    e.extradata.clear(); // the table's `extra` says which the line has
    e.kind = match (get_bool(t, "comment", c)?, e.kind) {
        (true, _) => EventKind::Comment,
        (false, EventKind::Comment) => EventKind::Dialogue,
        // SSA's Picture, Sound, Movie and Command lines, which Aegisub does not read at all:
        // a script that writes one back as it got it (not a comment) leaves it what it is
        (false, kind) => kind,
    };
    e.layer = get_int(t, "layer", c)? as i32;
    e.start = Time(get_int(t, "start_time", c)?.clamp(0, 35_999_994));
    e.end = Time(get_int(t, "end_time", c)?.clamp(0, 35_999_994));
    e.style = get_str(t, "style", c)?;
    e.actor = get_str(t, "actor", c)?;
    e.margin_l = get_int(t, "margin_l", c)? as i32;
    e.margin_r = get_int(t, "margin_r", c)? as i32;
    let mv = get_int(t, "margin_t", c)? as i32;
    if mv != e.margin_v {
        e.margin_b = mv;
    }
    e.margin_v = mv;
    e.effect = get_str(t, "effect", c)?;
    e.text = get_str(t, "text", c)?;
    let mut ids = Vec::new();
    match t.get::<Value>("extra").map_err(|e| e.to_string())? {
        Value::Nil => {}
        Value::Table(xt) => {
            for pair in xt.pairs::<Value, Value>() {
                let (k, v) = pair.map_err(|e| e.to_string())?;
                let Value::String(k) = k else { continue };
                let v = match v {
                    Value::String(s) => s.as_bytes().to_vec(),
                    // read again as a string: Lua's own number formatting
                    Value::Integer(_) | Value::Number(_) => (xt.get::<mlua::LuaString>(k.clone()))
                        .map_err(|e| e.to_string())?
                        .as_bytes()
                        .to_vec(),
                    _ => b"<not a string>".to_vec(),
                };
                ids.push(x(k.as_bytes().to_vec(), v));
            }
            ids.sort_unstable();
            ids.dedup();
        }
        _ => return Err("dialogue extradata must be a table".into()),
    }
    Ok(LuaEvent {
        event: e,
        extra: ids,
    })
}

/// Gives the id of an extradata key and value ([`Extra::id`]).
type ExtraId<'a> = dyn FnMut(Vec<u8>, Vec<u8>) -> u32 + 'a;

/// Convert a Lua value to a line; `base` is the line it replaces (if any). Reading the fields
/// runs the table's metamethods, which may use the subtitles object themselves: never call this
/// with the state locked ([`Handle::extra_id`] locks only while it looks an id up).
fn value_line(v: &Value, base: Option<&Line>, x: &mut ExtraId) -> Res<Line> {
    let Value::Table(t) = v else {
        return Err("Can't convert a non-table value to AssEntry".into());
    };
    let class = match t.get::<Option<mlua::LuaString>>("class") {
        Ok(Some(s)) => s.to_string_lossy().to_lowercase(),
        _ => return Err("Table lacks 'class' field, can't convert to AssEntry".into()),
    };
    match class.as_str() {
        "info" => {
            let key = get_str(t, "key", "info")?;
            let value = get_str(t, "value", "info")?;
            let base = match base {
                Some(Line::Info(i)) => i.base.clone(),
                _ => None,
            };
            Ok(Line::Info(Arc::new(InfoLine { key, value, base })))
        }
        "style" => {
            let (b, cur) = match base {
                Some(Line::Style { base, style }) => (
                    base.clone(),
                    style.as_deref().or(base.as_ref().map(|b| &b.style)),
                ),
                _ => (None, None),
            };
            Ok(Line::Style {
                style: Some(Arc::new(table_style(t, cur)?)),
                base: b,
            })
        }
        "dialogue" => {
            let (b, cur) = match base {
                Some(Line::Event { base, event }) => (
                    base.clone(),
                    event
                        .as_ref()
                        .map(|e| &e.event)
                        .or(base.as_ref().map(|b| &b.event)),
                ),
                _ => (None, None),
            };
            Ok(Line::Event {
                event: Some(Arc::new(table_event(t, cur, x)?)),
                base: b,
            })
        }
        other => Err(format!("Found line with unknown class: {other}")),
    }
}

// ---- karaoke ----------------------------------------------------------------------

struct KSyl {
    start: i64,
    duration: i64,
    tag: String,
    text: String,
    stripped: String,
}

/// Aegisub `AssKaraoke::ParseSyllables` (no normalisation, no auto-split).
fn karaoke(e: &Event) -> Vec<KSyl> {
    use fs_core::tags::{Block, Line as TagLine};
    let mut syls = Vec::new();
    let mut cur = KSyl {
        start: 0,
        duration: 0,
        tag: "\\k".into(),
        text: String::new(),
        stripped: String::new(),
    };
    for b in &TagLine::parse(&e.text).blocks {
        match b {
            Block::Text(t) => {
                cur.text.push_str(t);
                cur.stripped.push_str(t);
            }
            Block::Comment(c) => {
                cur.text.push('{');
                cur.text.push_str(c);
                cur.text.push('}');
            }
            Block::Drawing { commands, .. } => cur.text.push_str(commands),
            Block::Override { tags, .. } => {
                let mut in_tag = false;
                for t in tags {
                    if t.name.to_ascii_lowercase().starts_with('k') {
                        if in_tag {
                            cur.text.push('}');
                            in_tag = false;
                        }
                        // Aegisub knows no other: `\kt50` is a `\k` of "t50", so of no length
                        let (tag, cs) = match t.name.as_str() {
                            "K" => ("kf", t.arg_f64(0)),
                            "k" | "kf" | "ko" => (t.name.as_str(), t.arg_f64(0)),
                            _ => ("k", None),
                        };
                        if cur.duration > 0 || !cur.stripped.is_empty() {
                            let start = cur.start + cur.duration;
                            syls.push(std::mem::replace(
                                &mut cur,
                                KSyl {
                                    start,
                                    duration: 0,
                                    tag: String::new(),
                                    text: String::new(),
                                    stripped: String::new(),
                                },
                            ));
                        } else {
                            cur.start += cur.duration;
                        }
                        cur.tag = format!("\\{tag}");
                        cur.duration = cs.unwrap_or(0.0).trunc() as i64 * 10;
                    } else {
                        if !in_tag {
                            cur.text.push('{');
                        }
                        in_tag = true;
                        t.write(&mut cur.text);
                    }
                }
                if in_tag {
                    cur.text.push('}');
                }
            }
        }
    }
    syls.push(cur);
    syls
}

// ---- the Lua handle ------------------------------------------------------------------

/// Shared with the runner, which takes the state when the run ends so a
/// stored subtitles object becomes invalid.
#[derive(Clone)]
pub(crate) struct Handle(pub Arc<Mutex<Option<State>>>);

type Ret = mlua::Result<MultiValue>;

fn ok(lua: &Lua, v: impl mlua::IntoLuaMulti) -> Ret {
    let mut mv = v.into_lua_multi(lua)?;
    mv.push_front(Value::Boolean(true));
    Ok(mv)
}

fn fail(lua: &Lua, msg: impl AsRef<str>) -> Ret {
    (false, msg.as_ref()).into_lua_multi(lua)
}

/// `luaL_typename` of an argument, "no value" for a missing one.
fn lua_type_name(v: &Value) -> &'static str {
    match v {
        Value::Nil => "no value",
        v => v.type_name(),
    }
}

/// `lua_tointeger` of a number or a numeric string, as Aegisub's `check_int`.
pub(crate) fn to_index(v: &Value) -> Option<i64> {
    match v {
        Value::Integer(i) => Some(*i),
        Value::Number(n) => Some(n.trunc() as i64),
        Value::String(s) => {
            let s = s.to_str().ok()?;
            let s = s.trim();
            let n = match s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
                Some(h) => i64::from_str_radix(h, 16).ok()? as f64,
                None => s.parse::<f64>().ok()?,
            };
            Some(n.trunc() as i64)
        }
        _ => None,
    }
}

impl Handle {
    fn with<R>(
        &self,
        lua: &Lua,
        modify: bool,
        f: impl FnOnce(&mut State) -> Res<R>,
    ) -> mlua::Result<Res<R>> {
        let _ = lua;
        let mut g = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let Some(st) = g.as_mut() else {
            return Ok(Err("Subtitles object is no longer valid".into()));
        };
        if modify && !st.can_modify {
            return Ok(Err(
                "Attempt to modify subtitles in read-only feature context.".into(),
            ));
        }
        Ok(f(st))
    }

    fn reply<R: mlua::IntoLuaMulti>(lua: &Lua, r: Res<R>) -> Ret {
        match r {
            Ok(v) => ok(lua, v),
            Err(e) => fail(lua, e),
        }
    }

    /// Whether the object can still be read, or changed for `modify` ([`with`](Self::with)'s
    /// errors), before the Lua values of a call are read.
    fn check(&self, lua: &Lua, modify: bool) -> mlua::Result<Res<()>> {
        self.with(lua, modify, |_| Ok(()))
    }

    /// The ids of the extradata a converted line names, each looked up under a lock of its own.
    fn extra_id(&self) -> impl FnMut(Vec<u8>, Vec<u8>) -> u32 + '_ {
        |key, value| {
            let mut g = self.0.lock().unwrap_or_else(|e| e.into_inner());
            g.as_mut().map_or(0, |st| st.extra.id(key, value))
        }
    }

    /// The lines of Lua values, read with the state unlocked.
    fn lines_of(&self, vals: &[Value]) -> Res<Vec<Line>> {
        let mut id = self.extra_id();
        vals.iter().map(|v| value_line(v, None, &mut id)).collect()
    }

    /// Aegisub's `ObjectAppend`: after the last line of the same class.
    fn append_lines(st: &mut State, lines: Vec<Line>) -> Res<()> {
        for line in lines {
            let class = line.class();
            let from_end = st.lines.iter().rev().position(|l| l.class() == class);
            let at = from_end.map_or(st.lines.len(), |p| st.lines.len() - p);
            st.touch(class);
            st.lines.insert(at, [line]);
        }
        Ok(())
    }

    fn insert_lines(st: &mut State, at: i64, lines: Vec<Line>) -> Res<()> {
        if at < 1 || at as usize > st.lines.len() + 1 {
            return Err("bad argument #1 to 'insert' (Out of range line index)".into());
        }
        if at as usize == st.lines.len() + 1 {
            // Aegisub: inserting after the last line appends, each line to its own section
            return Self::append_lines(st, lines);
        }
        lines.iter().for_each(|l| st.touch(l.class()));
        st.lines.insert(at as usize - 1, lines);
        Ok(())
    }

    fn delete_lines(st: &mut State, mut ids: Vec<i64>) -> Res<()> {
        let n = st.lines.len() as i64;
        for &i in &ids {
            if i < 1 || i > n {
                return Err("bad argument #1 to 'delete' (Out of range line index)".into());
            }
        }
        ids.sort_unstable();
        ids.dedup();
        let ids: Vec<usize> = ids.into_iter().map(|i| i as usize - 1).collect();
        for c in st.lines.remove_sorted(&ids) {
            st.touch(c);
        }
        Ok(())
    }
}

impl UserData for Handle {
    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_method("len", |lua, h, ()| {
            let r = h.with(lua, false, |st| Ok(st.lines.len()))?;
            Handle::reply(lua, r)
        });
        m.add_method("get", |lua, h, i: Value| {
            let g = h.0.lock().unwrap_or_else(|e| e.into_inner());
            let Some(st) = g.as_ref() else {
                return fail(lua, "Subtitles object is no longer valid");
            };
            let i = to_index(&i).unwrap_or(0);
            let line = usize::try_from(i - 1).ok().and_then(|k| st.lines.get(k));
            let Some(line) = line else {
                return fail(
                    lua,
                    format!("Requested out-of-range line from subtitle file: {i}"),
                );
            };
            ok(lua, line_table(lua, st, line)?)
        });
        m.add_method("set", |lua, h, (i, v): (Value, Value)| {
            let i = to_index(&i).unwrap_or(0);
            if i > 0 && v.is_nil() {
                let r = h.with(lua, true, |st| Handle::delete_lines(st, vec![i]))?;
                return Handle::reply(lua, r);
            }
            // the line it replaces, then the new one read with the state unlocked: the table's
            // metamethods may read the subtitles themselves
            let old = h.with(lua, true, |st| {
                if i <= 0 {
                    return Ok(None);
                }
                (st.lines.get(i as usize - 1).cloned().map(Some))
                    .ok_or_else(|| format!("Requested out-of-range line from subtitle file: {i}"))
            })?;
            let old = match old {
                Ok(old) => old,
                Err(msg) => return fail(lua, msg),
            };
            let line = match value_line(&v, old.as_ref(), &mut h.extra_id()) {
                Ok(line) => line,
                Err(msg) => return fail(lua, msg),
            };
            let r = h.with(lua, true, |st| {
                if i == 0 {
                    return Handle::append_lines(st, vec![line]);
                }
                if i < 0 {
                    return Handle::insert_lines(st, -i, vec![line]);
                }
                // a metamethod may have removed lines meanwhile
                let Some(slot) = st.lines.get_mut(i as usize - 1) else {
                    return Err(format!(
                        "Requested out-of-range line from subtitle file: {i}"
                    ));
                };
                let classes = [slot.class(), line.class()];
                *slot = line;
                classes.into_iter().for_each(|c| st.touch(c));
                Ok(())
            })?;
            Handle::reply(lua, r)
        });
        m.add_method("delete", |lua, h, args: MultiValue| {
            let mut ids = Vec::new();
            for (k, a) in args.iter().enumerate() {
                match a {
                    Value::Table(t) => {
                        // every value of the table, as Aegisub's lua_for_each walks it
                        for pair in t.pairs::<Value, Value>() {
                            match to_index(&pair?.1) {
                                Some(i) => ids.push(i),
                                None => {
                                    return fail(
                                        lua,
                                        "bad argument #-1 to 'delete' (number expected)",
                                    );
                                }
                            }
                        }
                    }
                    v => match to_index(v) {
                        Some(i) => ids.push(i),
                        None => {
                            return fail(
                                lua,
                                format!("bad argument #{} to 'delete' (number expected)", k + 1),
                            );
                        }
                    },
                }
            }
            let r = h.with(lua, true, |st| Handle::delete_lines(st, ids))?;
            Handle::reply(lua, r)
        });
        m.add_method("deleterange", |lua, h, (a, b): (Value, Value)| {
            let (Some(a), Some(b)) = (to_index(&a), to_index(&b)) else {
                return fail(lua, "bad argument to 'deleterange' (number expected)");
            };
            if a < 0 || b < 0 {
                return fail(lua, "bad argument to 'deleterange' (must be >= 0)");
            }
            let r = h.with(lua, true, |st| {
                let a = a.max(1) as usize;
                let b = (b as usize).min(st.lines.len());
                if a <= b {
                    for c in st.lines.remove(a - 1, b - a + 1) {
                        st.touch(c);
                    }
                }
                Ok(())
            })?;
            Handle::reply(lua, r)
        });
        m.add_method("insert", |lua, h, args: MultiValue| {
            let mut it = args.into_iter();
            let at = it.next().as_ref().and_then(to_index).unwrap_or(0);
            let vals: Vec<Value> = it.collect();
            if let Err(msg) = h.check(lua, true)? {
                return fail(lua, msg);
            }
            let lines = match h.lines_of(&vals) {
                Ok(lines) => lines,
                Err(msg) => return fail(lua, msg),
            };
            let r = h.with(lua, true, |st| Handle::insert_lines(st, at, lines))?;
            Handle::reply(lua, r)
        });
        m.add_method("append", |lua, h, args: MultiValue| {
            let vals: Vec<Value> = args.into_iter().collect();
            if let Err(msg) = h.check(lua, true)? {
                return fail(lua, msg);
            }
            let lines = match h.lines_of(&vals) {
                Ok(lines) => lines,
                Err(msg) => return fail(lua, msg),
            };
            let r = h.with(lua, true, |st| Handle::append_lines(st, lines))?;
            Handle::reply(lua, r)
        });
        m.add_method("script_resolution", |lua, h, ()| {
            let r = h.with(lua, false, |st| Ok(st.resolution))?;
            Handle::reply(lua, r)
        });
        m.add_method("parse_karaoke", |lua, h, line: Value| {
            // extradata ids do not matter here: the line is only read
            let mut scratch = Extra::default();
            let r = h.check(lua, false)?.and_then(|()| {
                match value_line(&line, None, &mut |k, v| scratch.id(k, v))? {
                    Line::Event { event: Some(e), .. } => Ok(e),
                    _ => Err("bad argument #1 to 'parse_karaoke_data' (Subtitle line must be a dialogue line)".into()),
                }
            });
            let e = match r {
                Ok(e) => e,
                Err(msg) => return fail(lua, msg),
            };
            let out = lua.create_table()?;
            let syl = |start: i64, dur: i64, tag: &str, text: &str, stripped: &str| -> mlua::Result<Table> {
                let t = lua.create_table_with_capacity(0, 6)?;
                t.set("duration", dur)?;
                t.set("start_time", start)?;
                t.set("end_time", start + dur)?;
                t.set("tag", tag)?;
                t.set("text", text)?;
                t.set("text_stripped", stripped)?;
                Ok(t)
            };
            out.raw_set(0, syl(0, 0, "", "", "")?)?;
            for (i, s) in karaoke(&e.event).iter().enumerate() {
                out.raw_set(i + 1, syl(s.start, s.duration, &s.tag, &s.text, &s.stripped)?)?;
            }
            ok(lua, out)
        });
        m.add_method("set_undo_point", |lua, h, desc: Value| {
            let given = lua_type_name(&desc);
            let desc = match &desc {
                Value::String(_) | Value::Integer(_) | Value::Number(_) => {
                    lua.coerce_string(desc)?.map(|s| s.to_string_lossy())
                }
                _ => None,
            };
            let mut g = h.0.lock().unwrap_or_else(|e| e.into_inner());
            let Some(st) = g.as_mut() else {
                return fail(lua, "Subtitles object is no longer valid");
            };
            if !st.can_set_undo {
                return fail(
                    lua,
                    "Attempt to set an undo point in a context where it makes no sense to do so.",
                );
            }
            if st.modified {
                // Aegisub reads the description only when there is something to commit
                let Some(desc) = desc else {
                    return fail(
                        lua,
                        format!(
                            "bad argument #1 to 'set_undo_point' (string expected, got {given})"
                        ),
                    );
                };
                // committed now, so the point costs what changed since the last one
                let doc = st.commit();
                st.undo_points.push((desc, doc));
            }
            ok(lua, ())
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_and_extradata_codec() {
        assert_eq!(parse_color("&H80FF0000&"), Color::rgba(0, 0, 255, 0x80));
        assert_eq!(parse_color("&H0000FF"), Color::rgb(255, 0, 0));
        assert_eq!(parse_color("#00FF00"), Color::rgb(0, 255, 0));
        assert_eq!(parse_color("rgb(1,2,3)"), Color::rgb(1, 2, 3));
        // the grammar of libaegisub/common/parser.cpp
        assert_eq!(parse_color("#00FF0080"), Color::rgb(0, 255, 0));
        assert_eq!(parse_color("#0f0"), Color::rgb(0, 255, 0));
        assert_eq!(parse_color("rgba( 1 , 2,3, 4 )"), Color::rgba(1, 2, 3, 4));
        assert_eq!(parse_color("rgb(1,2,300)"), Color::default());
        assert_eq!(parse_color("FF00FF"), Color::rgb(255, 0, 255));
        assert_eq!(parse_color("&00FF00&  "), Color::rgb(0, 255, 0));
        assert_eq!(parse_color("00FF00"), Color::default());
        assert_eq!(parse_color(" &H0000FF&"), Color::default());
        assert_eq!(parse_color("-1"), Color::rgba(255, 255, 255, 255));
        assert_eq!(parse_color("255"), Color::rgb(255, 0, 0));
        assert_eq!(parse_color("4294967295"), Color::default());
        assert_eq!(parse_color("&H1234567&"), Color::default());
        assert_eq!(parse_color(""), Color::default());
        assert_eq!(parse_color("junk"), Color::default());
        assert!(hidden_info("Video File") && hidden_info("Automation Settings x"));
        assert!(!hidden_info("video file") && !hidden_info("Title"));
        assert_eq!(inline_decode(&inline_encode("a,b:c|#\n")), b"a,b:c|#\n");
    }

    #[test]
    fn extradata_values_keep_their_bytes() {
        assert_eq!(encode_value("ż, xyz".as_bytes()), "eż#2C xyz");
        // more than a third of it numbers: UUEncode is shorter
        assert_eq!(encode_value(b"#,:|"), "u)SQ[@!");
        assert_eq!(encode_value(b""), "e");
        assert_eq!(encode_key(b"k,\xFF"), "k#2C#FF");
        for value in [
            &b"\xFF\xFEz"[..],
            b"\0\x01\x02\x03",
            b"plain",
            "ąść".as_bytes(),
        ] {
            let line = encode_value(value);
            let back = match line.split_at(1) {
                ("u", v) => uu_decode(v),
                (_, v) => inline_decode(v),
            };
            assert_eq!(back, value, "{line}");
        }
    }

    #[test]
    fn karaoke_syllables_match_aegisub() {
        let e = Event {
            text: r"{\k10}ka{\K20\b1}ra{\kf0}{\k30}oke".into(),
            ..Default::default()
        };
        let s = karaoke(&e);
        let tags: Vec<_> = s
            .iter()
            .map(|s| (s.tag.as_str(), s.start, s.duration, s.text.as_str()))
            .collect();
        assert_eq!(
            tags,
            vec![
                ("\\k", 0, 100, "ka"),
                ("\\kf", 100, 200, "{\\b1}ra"),
                ("\\k", 300, 300, "oke"),
            ]
        );
        let e = Event {
            text: r"{\k(20)}a{\kt50}b{\ko10}c".into(),
            ..Default::default()
        };
        let read: Vec<_> = (karaoke(&e).into_iter())
            .map(|s| (s.tag, s.start, s.duration))
            .collect();
        assert_eq!(
            read,
            [
                ("\\k".into(), 0, 200),
                ("\\k".into(), 200, 0),
                ("\\ko".into(), 200, 100)
            ]
        );
    }

    fn info(k: &str) -> Line {
        Line::Info(Arc::new(InfoLine {
            key: k.into(),
            value: String::new(),
            base: None,
        }))
    }

    fn keys(l: &Lines) -> String {
        l.iter()
            .map(|l| match l {
                Line::Info(i) => i.key.as_str(),
                _ => "?",
            })
            .collect()
    }

    #[test]
    fn gap_buffer_keeps_the_order() {
        assert!(std::mem::size_of::<Line>() <= 24);
        let mut l: Lines = "abcdef".chars().map(|c| info(&c.to_string())).collect();
        l.insert(2, [info("X"), info("Y")]);
        assert_eq!(keys(&l), "abXYcdef");
        assert_eq!(l.remove(1, 2), [0, 0]);
        assert_eq!(keys(&l), "aYcdef");
        l.insert(6, [info("Z")]);
        l.insert(0, [info("0")]);
        assert_eq!(keys(&l), "0aYcdefZ");
        assert_eq!(l.remove_sorted(&[0, 3, 7]).len(), 3);
        assert_eq!(keys(&l), "aYdef");
        assert_eq!(l.remove_sorted(&[1, 2]).len(), 2);
        assert_eq!(keys(&l), "aef");
        let got: String = (0..l.len())
            .map(|i| match l.get(i).unwrap() {
                Line::Info(x) => x.key.clone(),
                _ => String::new(),
            })
            .collect();
        assert_eq!(got, "aef");
        assert!(l.get(3).is_none());
        assert_eq!(l.take_all().count(), 3);
    }
}
