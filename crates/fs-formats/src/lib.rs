//! Subtitle file formats: loading and saving ASS/SSA, SRT, MPL2, MicroDVD, TMP and TTXT with
//! encoding detection, and Aegisub's export-only Encore, TranStation and EBU STL.

mod ebu_tables;
pub mod encoding;
pub mod export;
mod lost;
pub mod markup;
pub mod simple;

use std::path::Path;

use encoding_rs::{Encoding, UTF_8};
use fs_core::model::AssVersion;
use fs_core::vfr::Framerate;
use fs_core::{Document, Event, EventKind, Time};

pub use lost::lost_on_save;
pub use simple::Sub;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Format {
    Ass,
    Ssa,
    Srt,
    Mpl2,
    MicroDvd,
    Tmp,
    /// MPEG-4 Timed Text (`.ttxt`).
    Ttxt,
    /// WebVTT (`.vtt`).
    Vtt,
}

impl Format {
    pub const ALL: [Format; 8] = [
        Format::Ass,
        Format::Ssa,
        Format::Srt,
        Format::Mpl2,
        Format::MicroDvd,
        Format::Tmp,
        Format::Ttxt,
        Format::Vtt,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Format::Ass => "ASS",
            Format::Ssa => "SSA",
            Format::Srt => "SRT",
            Format::Mpl2 => "MPL2",
            Format::MicroDvd => "MicroDVD",
            Format::Tmp => "TMP",
            Format::Ttxt => "TTXT",
            Format::Vtt => "WebVTT",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Format::Ass => "ass",
            Format::Ssa => "ssa",
            Format::Srt => "srt",
            Format::Mpl2 | Format::Tmp => "txt",
            Format::MicroDvd => "sub",
            Format::Ttxt => "ttxt",
            Format::Vtt => "vtt",
        }
    }

    pub fn from_name(s: &str) -> Option<Format> {
        Some(match s.trim().to_ascii_lowercase().as_str() {
            "ass" => Format::Ass,
            "ssa" => Format::Ssa,
            "srt" | "subrip" => Format::Srt,
            "mpl2" | "mpl" => Format::Mpl2,
            "microdvd" | "mdvd" | "sub" => Format::MicroDvd,
            "tmp" | "tmplayer" => Format::Tmp,
            "ttxt" => Format::Ttxt,
            "vtt" | "webvtt" => Format::Vtt,
            _ => return None,
        })
    }

    /// Whether the format can hold full ASS styling.
    pub fn is_ass(self) -> bool {
        matches!(self, Format::Ass | Format::Ssa)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("could not recognise the subtitle format")]
    UnknownFormat,
    #[error("the file contains no subtitles")]
    Empty,
    #[error("the file is read-only: save it under another name or clear its read-only attribute")]
    ReadOnly,
}

/// Detect the format from content (and the file extension as a tiebreaker).
pub fn detect_format(text: &str, ext: Option<&str>) -> Option<Format> {
    let ext = ext.map(|e| e.to_ascii_lowercase());
    let sample: Vec<&str> = text
        .lines()
        .map(|l| l.trim().trim_start_matches('\u{feff}'))
        .filter(|l| !l.is_empty())
        .take(20)
        .collect();
    // a comment may come before [Script Info]
    if sample
        .iter()
        .any(|l| l.eq_ignore_ascii_case("[script info]") || l.eq_ignore_ascii_case("[events]"))
    {
        // the script type is said before the events, and a heavily typeset script is a hundred
        // megabytes of those: they are not looked through for it
        let ssa = sample.iter().any(|l| l.eq_ignore_ascii_case("[v4 styles]"))
            || text
                .lines()
                .map(str::trim)
                .take_while(|l| !l.eq_ignore_ascii_case("[events]"))
                .any(|l| l.eq_ignore_ascii_case("ScriptType: v4.00"));
        return Some(if ssa { Format::Ssa } else { Format::Ass });
    }
    if sample.iter().take(3).any(|l| l.starts_with("<TextStream")) {
        return Some(Format::Ttxt);
    }
    // before SRT, whose timing line WebVTT shares
    if simple::is_vtt(text) {
        return Some(Format::Vtt);
    }
    if sample.iter().any(|l| l.contains("-->")) {
        return Some(Format::Srt);
    }
    let is_mdvd = |l: &&str| {
        l.starts_with('{')
            && l[1..]
                .split_once('}')
                .is_some_and(|(n, r)| n.trim().parse::<i64>().is_ok() && r.starts_with('{'))
    };
    let is_mpl = |l: &&str| {
        l.starts_with('[')
            && l[1..]
                .split_once(']')
                .is_some_and(|(n, r)| n.trim().parse::<i64>().is_ok() && r.starts_with('['))
    };
    let is_tmp = |l: &&str| simple::tmp_line(l).is_some();
    let count = |f: &dyn Fn(&&str) -> bool| sample.iter().filter(|l| f(l)).count();
    let (m, p, t) = (count(&is_mdvd), count(&is_mpl), count(&is_tmp));
    let best = [(m, Format::MicroDvd), (p, Format::Mpl2), (t, Format::Tmp)]
        .into_iter()
        .max_by_key(|x| x.0)?;
    if best.0 > 0 {
        return Some(best.1);
    }
    // the name alone only for an empty file: text in none of the formats is not opened as one, to
    // be emptied by the next save
    if !sample.is_empty() {
        return None;
    }
    match ext.as_deref() {
        Some("ass") => Some(Format::Ass),
        Some("ssa") => Some(Format::Ssa),
        Some("srt") => Some(Format::Srt),
        Some("vtt") => Some(Format::Vtt),
        _ => None,
    }
}

#[derive(Debug, Clone)]
pub struct LoadOptions {
    /// Force a specific encoding instead of detecting.
    pub encoding: Option<&'static Encoding>,
    /// Force a format instead of detecting.
    pub format: Option<Format>,
    /// Frame rate for MicroDVD files without an FPS header.
    pub fps: Framerate,
    /// Maximum line duration for TMP (which has no end times).
    pub tmp_max_duration: Time,
    /// How plain text is read (Aegisub's "Text import options").
    pub text: TextImport,
}

impl Default for LoadOptions {
    fn default() -> Self {
        LoadOptions {
            encoding: None,
            format: None,
            fps: Framerate::from_rational(24000, 1001, true).unwrap(),
            tmp_max_duration: Time(5000),
            text: TextImport::default(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct TextImport {
    /// Text up to it names the actor; empty reads no actors.
    pub actor_separator: String,
    /// A line starting with it is a comment; empty makes none.
    pub comment_starter: String,
    /// Empty lines become empty comments instead of being left out.
    pub include_blank: bool,
}

impl Default for TextImport {
    fn default() -> Self {
        TextImport {
            actor_separator: ":".into(),
            comment_starter: "#".into(),
            include_blank: false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Loaded {
    pub doc: Document,
    pub format: Format,
    pub encoding: &'static Encoding,
    pub bom: bool,
    /// FPS declared inside a MicroDVD file.
    pub declared_fps: Option<f64>,
    pub warnings: Vec<fs_core::ass::ParseWarning>,
}

pub fn load_file(path: &Path, opts: &LoadOptions) -> Result<Loaded, Error> {
    let bytes = std::fs::read(path)?;
    load_bytes(&bytes, path.extension().and_then(|e| e.to_str()), opts)
}

pub fn load_bytes(bytes: &[u8], ext: Option<&str>, opts: &LoadOptions) -> Result<Loaded, Error> {
    let (text, dec) = encoding::decode(bytes, opts.encoding);
    let format = opts
        .format
        .or_else(|| detect_format(&text, ext))
        .ok_or(Error::UnknownFormat)?;
    let mut declared_fps = None;
    let (doc, warnings) = match format {
        Format::Ass | Format::Ssa => {
            let (mut d, w) = Document::parse_with_warnings(&text);
            d.bom = dec.bom;
            (d, w)
        }
        Format::Srt => (from_text(simple::parse_srt(&text), &text), Vec::new()),
        Format::Vtt => (from_text(simple::parse_vtt(&text), &text), Vec::new()),
        Format::Mpl2 => (from_text(simple::parse_mpl2(&text), &text), Vec::new()),
        Format::MicroDvd => {
            let (subs, fps) = simple::parse_microdvd(&text, &opts.fps);
            declared_fps = fps;
            (from_text(subs, &text), Vec::new())
        }
        Format::Tmp => (
            from_text(simple::parse_tmp(&text, opts.tmp_max_duration), &text),
            Vec::new(),
        ),
        Format::Ttxt => (
            from_text(
                export::parse_ttxt(&text).ok_or(Error::UnknownFormat)?,
                &text,
            ),
            Vec::new(),
        ),
    };
    // lines that looked like the format but none read: an empty grid would empty the file on save
    if !format.is_ass()
        && doc.event_count() == 0
        && !text.trim_start_matches('\u{feff}').trim().is_empty()
    {
        return Err(Error::Empty);
    }
    // the styles section says which of the two a script is, as the writer reads it: a `ScriptType`
    // that disagrees would have the first save convert the file
    let format = match format {
        Format::Ass | Format::Ssa if doc.version() == AssVersion::Ssa => Format::Ssa,
        Format::Ass | Format::Ssa => Format::Ass,
        f => f,
    };
    Ok(Loaded {
        doc,
        format,
        encoding: dec.encoding,
        bom: dec.bom,
        declared_fps,
        warnings,
    })
}

/// Aegisub's plain text import: an event per line, timed 0; "Actor: text" names the actor (kept
/// for the indented lines after it), a line starting with the comment starter or left empty is a
/// comment. The separators come from `opts.text`.
pub fn load_plain_text(bytes: &[u8], opts: &LoadOptions) -> Result<Loaded, Error> {
    let (text, dec) = encoding::decode(bytes, opts.encoding);
    if text.starts_with("# timecode") {
        return Err(Error::UnknownFormat); // a timecodes file, not subtitles
    }
    let TextImport {
        actor_separator: sep,
        comment_starter: rem,
        include_blank,
    } = &opts.text;
    let mut doc = Document::new();
    doc.remove_event(0);
    let mut actor = "";
    for line in text.lines().filter(|l| *include_blank || !l.is_empty()) {
        let (mut value, comment) = match line.strip_prefix(rem.as_str()) {
            Some(v) if !rem.is_empty() => (v, true),
            _ => (line, false),
        };
        // Aegisub drops one byte of a longer separator; the whole one goes here
        if !comment
            && !sep.is_empty()
            && !value.starts_with([' ', '\t'])
            && let Some((a, rest)) = value.split_once(sep.as_str())
        {
            actor = a.trim();
            value = rest;
        }
        let value = value.trim_start();
        let mut ev = Event::dialogue(Time(0), Time(0), "Default", value);
        if comment || value.is_empty() {
            ev.kind = EventKind::Comment;
        } else {
            ev.actor = actor.to_string();
        }
        doc.push_event(ev);
    }
    Ok(Loaded {
        doc,
        format: Format::Ass,
        encoding: dec.encoding,
        bom: dec.bom,
        declared_fps: None,
        warnings: Vec::new(),
    })
}

/// Aegisub's plain text export: "Actor: text" when most dialogue lines name one, comments as
/// "# text", without tags and drawings; lines left with no text are skipped.
pub fn write_plain_text(doc: &Document) -> String {
    let events: Vec<&Event> = (0..doc.event_count())
        .filter_map(|i| doc.event(i))
        .collect();
    let dialogue = events.iter().filter(|e| e.kind != EventKind::Comment);
    let named = dialogue.clone().filter(|e| !e.actor.is_empty()).count();
    let actors = named > dialogue.count() / 2;
    let mut out = String::new();
    for e in events {
        let text = fs_core::tags::visible_text(&e.text);
        if text.is_empty() {
            continue;
        }
        if e.kind == EventKind::Comment {
            out += "# ";
        }
        if actors {
            out += &e.actor;
            out += ": ";
        }
        out += &text;
        out += "\n";
    }
    doc.default_ending.apply(out)
}

/// The document of a file in a simple format: its lines, and the line ending the file has, which
/// a save of it keeps.
fn from_text(subs: Vec<Sub>, text: &str) -> Document {
    document_of(subs, fs_core::text::ending_of(text))
}

/// Build an ASS document (default style, 1920×1080) from simple subtitles.
pub fn from_subs(subs: Vec<Sub>) -> Document {
    document_of(subs, fs_core::text::LineEnding::default_for_new())
}

fn document_of(subs: Vec<Sub>, ending: fs_core::text::LineEnding) -> Document {
    let mut doc = Document::with_ending(ending);
    doc.remove_event(0);
    for s in subs {
        doc.push_event(Event::dialogue(s.start, s.end, "Default", &s.text));
    }
    doc
}

/// Dialogue lines of a document as simple subtitles, sorted by start time
/// (comments and lines of only tags or drawings are skipped; empty ones, timed before they are
/// typed, are kept as Aegisub keeps them).
pub fn to_subs(doc: &Document) -> Vec<Sub> {
    let mut v: Vec<Sub> = doc
        .events()
        .iter()
        .map(|e| &e.event)
        .filter(|e| {
            e.kind == EventKind::Dialogue && (e.text.is_empty() || has_visible_text(&e.text))
        })
        .map(|e| Sub {
            start: e.start,
            end: e.end,
            text: e.text.clone(),
        })
        .collect();
    v.sort_by_key(|s| s.start);
    v
}

/// Whether a line has any text that survives conversion to a simple format
/// (drawings and tag-only lines do not).
fn has_visible_text(text: &str) -> bool {
    // anything but spaces and the \N, \n, \h escapes shows
    let shows = |t: &str| {
        let mut it = t.chars().peekable();
        while let Some(c) = it.next() {
            if c == '\\' && it.next_if(|n| matches!(n, 'N' | 'n' | 'h')).is_some() {
                continue;
            }
            if !c.is_whitespace() {
                return true;
            }
        }
        false
    };
    if !text.contains('{') {
        return shows(text);
    }
    if !text.contains("\\p") {
        // no drawing to tell from text: what stands outside the blocks, without parsing their
        // tags (an unclosed "{" is text, as the parser has it)
        let mut rest = text;
        while let Some(open) = rest.find('{') {
            if shows(&rest[..open]) {
                return true;
            }
            match rest[open..].find('}') {
                Some(close) => rest = &rest[open + close + 1..],
                None => return shows(&rest[open..]),
            }
        }
        return shows(rest);
    }
    markup::ass_to_runs(text)
        .0
        .iter()
        .any(|r| !r.text.trim().is_empty())
}

#[derive(Debug, Clone)]
pub struct SaveOptions {
    pub encoding: &'static Encoding,
    pub bom: bool,
    /// Frame rate for MicroDVD output.
    pub fps: Framerate,
    /// Write the `{1}{1}fps` header in MicroDVD.
    pub microdvd_fps_header: bool,
    /// How long the last TTXT line shows (Aegisub's default line duration).
    pub default_duration: Time,
}

impl Default for SaveOptions {
    fn default() -> Self {
        SaveOptions {
            encoding: UTF_8,
            bom: true,
            fps: Framerate::from_rational(24000, 1001, true).unwrap(),
            microdvd_fps_header: true,
            default_duration: Time(3000),
        }
    }
}

/// Serialise a document in the given format.
pub fn save_bytes(doc: &Document, format: Format, opts: &SaveOptions) -> Vec<u8> {
    encoding::encode(&save_text(doc, format, opts), opts.encoding, opts.bom)
}

/// In the line ending the document has: the one of the file it was read from, LF for a new one
/// (Aegisub 3.5.1 writes LF everywhere; a file that has CRLF is not rewritten to it line by line
/// here).
fn save_text(doc: &Document, format: Format, opts: &SaveOptions) -> String {
    let lines = |text: String| doc.default_ending.apply(text);
    match format {
        // an SSA script saved as ASS becomes one, and the other way (Aegisub)
        Format::Ass if doc.version() == AssVersion::Ssa => {
            convert(doc, AssVersion::Ass).to_ass_string()
        }
        Format::Ssa if doc.version() != AssVersion::Ssa => {
            convert(doc, AssVersion::Ssa).to_ass_string()
        }
        Format::Ass | Format::Ssa => doc.to_ass_string(),
        Format::Srt => lines(simple::write_srt(&to_subs(doc))),
        Format::Vtt => lines(simple::write_vtt(&to_subs(doc))),
        Format::Mpl2 => lines(simple::write_mpl2(&to_subs(doc))),
        Format::MicroDvd => lines(simple::write_microdvd(
            &to_subs(doc),
            &opts.fps,
            opts.microdvd_fps_header,
        )),
        Format::Tmp => lines(simple::write_tmp(&to_subs(doc))),
        Format::Ttxt => export::write_ttxt(doc, opts.default_duration),
    }
}

/// The override tags `markup` converts.
const CONVERTED_TAGS: [&str; 10] = ["i", "b", "u", "s", "c", "1c", "an", "a", "fn", "fs"];

/// Whether `format` holds all of `doc` (Aegisub's CanSave): lines of the one style with no
/// actor, effect, margins or layer, tags the format can say, no attachments, and the text it
/// writes reads back the same. Save goes to an ASS name otherwise.
pub fn lossless(doc: &Document, format: Format, opts: &SaveOptions) -> bool {
    format.is_ass() || lossless_text(doc, format, opts).is_some()
}

/// The text a save in `format`, one of the simple ones, writes when it holds all of `doc`
/// ([`lossless`]): the check has to write it, so the save after it need not.
pub fn lossless_text(doc: &Document, format: Format, opts: &SaveOptions) -> Option<String> {
    use fs_core::tags::{Block, Line};
    let plain = |e: &Event| {
        e.kind == EventKind::Dialogue
            && e.style == "Default"
            && e.actor.is_empty()
            && e.effect.is_empty()
            && (e.layer, e.margin_l, e.margin_r, e.margin_v) == (0, 0, 0, 0)
            && (!e.text.contains('{')
                || Line::parse(&e.text).blocks.iter().all(|b| match b {
                    Block::Override { tags, .. } => tags
                        .iter()
                        .all(|t| CONVERTED_TAGS.contains(&t.name.as_str())),
                    Block::Text(_) => true,
                    Block::Drawing { .. } | Block::Comment(_) => false,
                }))
    };
    let mut evs: Vec<&Event> = doc.events().iter().map(|e| &e.event).collect();
    if !doc.attachments().is_empty() || !evs.iter().all(|e| plain(e)) {
        return None;
    }
    // what the format cannot say (italics in part of an MPL2 line …) does not come back
    let text = save_text(doc, format, opts);
    let back = read_back(&text, format, opts);
    let canon = |t: &str| {
        let (runs, an) = markup::ass_to_runs(t);
        markup::runs_to_ass(&runs, an)
    };
    evs.sort_by_key(|e| e.start);
    let whole = evs.len() == back.len()
        && evs
            .iter()
            .zip(&back)
            .all(|(e, b)| e.text == b.text || canon(&e.text) == canon(&b.text));
    whole.then_some(text)
}

/// The lines of the `text` a save in the simple `format` writes.
fn read_back(text: &str, format: Format, opts: &SaveOptions) -> Vec<Sub> {
    match format {
        Format::Srt => simple::parse_srt(text),
        Format::Vtt => simple::parse_vtt(text),
        Format::Mpl2 => simple::parse_mpl2(text),
        Format::MicroDvd => simple::parse_microdvd(text, &opts.fps).0,
        Format::Ttxt => export::parse_ttxt(text).unwrap_or_default(),
        _ => simple::parse_tmp(text, LoadOptions::default().tmp_max_duration),
    }
}

/// `doc` cut down to what `format` holds (Kainote's conversion): the lines a save writes, read
/// back, in place of its events, and no attachments. ASS and SSA hold it all.
pub fn reduce(doc: &mut Document, format: Format, opts: &SaveOptions) {
    if format.is_ass() {
        return;
    }
    let subs = read_back(&save_text(doc, format, opts), format, opts);
    doc.retain_events(|_| false);
    for s in subs {
        doc.push_event(Event::dialogue(s.start, s.end, "Default", &s.text));
    }
    for a in doc.attachments() {
        doc.remove_attachment(a.font, &a.name);
    }
}

/// [`save_bytes`] that loses no character: the bytes, and the encoding and BOM they are in,
/// which is UTF-8 with a BOM (the one Aegisub always saves in) when `opts.encoding` lacks a
/// character of the text. [`save_bytes`] alone would write such a character as `&#9834;`.
pub fn save_bytes_fitting(
    doc: &Document,
    format: Format,
    opts: &SaveOptions,
) -> (Vec<u8>, &'static Encoding, bool) {
    bytes_fitting(&save_text(doc, format, opts), opts)
}

fn bytes_fitting(text: &str, opts: &SaveOptions) -> (Vec<u8>, &'static Encoding, bool) {
    let (enc, bom) = if encoding::holds(text, opts.encoding) {
        (opts.encoding, opts.bom)
    } else {
        (UTF_8, true)
    };
    (encoding::encode(text, enc, bom), enc, bom)
}

/// The encoding and BOM it was written with ([`save_bytes_fitting`]).
pub fn save_file(
    doc: &Document,
    path: &Path,
    format: Format,
    opts: &SaveOptions,
) -> Result<(&'static Encoding, bool), Error> {
    save_text_file(&save_text(doc, format, opts), path, opts)
}

/// [`save_file`] of a text there already is ([`lossless_text`]).
pub fn save_text_file(
    text: &str,
    path: &Path,
    opts: &SaveOptions,
) -> Result<(&'static Encoding, bool), Error> {
    let (bytes, enc, bom) = bytes_fitting(text, opts);
    if is_read_only(path) {
        return Err(Error::ReadOnly);
    }
    replace_file(path, &bytes)?;
    Ok((enc, bom))
}

fn is_read_only(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.permissions().readonly())
}

/// Writes a file whole or not at all: under another name first, which then takes the file's
/// place. That name is this save's alone (Aegisub 3.5.1 names its own by the thread): an autosave,
/// another window or another instance writing the same file at the same moment each rename a whole
/// file into place. A read-only file is left alone, and the error says so (Kainote's), not with
/// the system's words.
pub fn replace_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if is_read_only(path) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            Error::ReadOnly,
        ));
    }
    static SAVES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let tmp = path.with_extension(format!(
        "{}.{}-{}.fs-tmp",
        path.extension().and_then(|e| e.to_str()).unwrap_or(""),
        std::process::id(),
        SAVES.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let write = || {
        let mut f = std::fs::File::create(&tmp)?;
        std::io::Write::write_all(&mut f, bytes)?;
        // on the disk before it takes the old file's name: a power cut after the rename would
        // otherwise leave an empty file in place of both (1-4 ms on an SSD)
        f.sync_all()
    };
    let written = write().and_then(|()| {
        // a player or a virus scanner holding the file a moment fails the rename: Aegisub tries 10 times
        let mut tries = 1;
        loop {
            match std::fs::rename(&tmp, path) {
                Err(e) if tries < 10 && e.kind() == std::io::ErrorKind::PermissionDenied => {
                    tries += 1;
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
                r => return r,
            }
        }
    });
    if written.is_err() {
        // no leftover next to the user's file
        let _ = std::fs::remove_file(&tmp);
    }
    written
}

/// `doc` in the sections of `version`: SSA's `[V4 Styles]` and Format lines or ASS's (legacy
/// alignment is the writer's, from the version). Everything else stays as it is: comments, the
/// attachments, Aegisub's project and extradata sections and the ones nobody knows.
pub fn convert(doc: &Document, version: AssVersion) -> Document {
    use fs_core::ass::{FormatLine, SectionBody};
    use fs_core::model::{EventField, StyleField};
    let mut out = doc.clone();
    out.set_info("ScriptType", version.script_type());
    // a new styles section takes the document's version, set above
    out.ensure_styles();
    out.ensure_events();
    for sec in &mut out.sections {
        let sec = std::sync::Arc::make_mut(sec);
        match &mut sec.body {
            SectionBody::Styles(st) => {
                sec.header.text = version.styles_header().into();
                st.version = version;
                let ending = st.format.as_ref().map_or(sec.header.ending, |f| f.ending);
                st.format = Some(FormatLine {
                    fields: StyleField::default_format(version),
                    orig: None,
                    ending,
                });
                // every line is written anew, in the fields of the version
                for e in &mut st.entries {
                    std::sync::Arc::make_mut(e).orig = None;
                }
            }
            SectionBody::Events(ev) => {
                let ending = ev.format.as_ref().map_or(sec.header.ending, |f| f.ending);
                ev.format = Some(FormatLine {
                    fields: EventField::default_format(version),
                    orig: None,
                    ending,
                });
                for e in &mut ev.entries {
                    std::sync::Arc::make_mut(e).orig = None;
                }
            }
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_text_import() {
        let text = "Anna: Hi there\n  and more\n\n# a note\nBob:   Yes: sure\n:\n";
        let l = load_plain_text(text.as_bytes(), &LoadOptions::default()).unwrap();
        let d = &l.doc;
        let evs: Vec<_> = (0..d.event_count())
            .map(|i| d.event(i).unwrap())
            .map(|e| {
                (
                    e.kind == EventKind::Comment,
                    e.actor.as_str(),
                    e.text.as_str(),
                )
            })
            .collect();
        assert_eq!(
            evs,
            [
                (false, "Anna", "Hi there"),
                (false, "Anna", "and more"), // indented: the actor goes on
                (true, "", "a note"),
                (false, "Bob", "Yes: sure"),
                (true, "", ""),
            ]
        );
        assert!(load_plain_text(b"# timecode format v2\n0\n", &LoadOptions::default()).is_err());
        // other separators, blank lines kept as empty comments
        let opts = LoadOptions {
            text: TextImport {
                actor_separator: " - ".into(),
                comment_starter: "//".into(),
                include_blank: true,
            },
            ..LoadOptions::default()
        };
        let o = load_plain_text("Ann - Hi: you\n\n//note\n#not\n".as_bytes(), &opts).unwrap();
        let rows: Vec<_> = (0..o.doc.event_count())
            .map(|i| o.doc.event(i).unwrap())
            .map(|e| {
                (
                    e.kind == EventKind::Comment,
                    e.actor.as_str(),
                    e.text.as_str(),
                )
            })
            .collect();
        assert_eq!(
            rows,
            [
                (false, "Ann", "Hi: you"),
                (true, "", ""),
                (true, "", "note"),
                (false, "Ann", "#not"),
            ]
        );
        // no separators: neither actors nor comments
        let none = LoadOptions {
            text: TextImport {
                actor_separator: String::new(),
                comment_starter: String::new(),
                include_blank: false,
            },
            ..LoadOptions::default()
        };
        let n = load_plain_text(b"A: b\n# c\n", &none).unwrap();
        assert_eq!(n.doc.event(0).unwrap().text, "A: b");
        assert_eq!(n.doc.event(1).unwrap().kind, EventKind::Dialogue);
        // and back, as Aegisub writes it (an actor column on every line, empty lines left out)
        assert_eq!(
            write_plain_text(d),
            "Anna: Hi there\nAnna: and more\n# : a note\nBob: Yes: sure\n"
        );
    }

    #[test]
    fn save_switches_to_utf8_for_what_the_encoding_lacks() {
        let dir = std::env::temp_dir().join(format!("fsed-enc-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("a.srt");
        let cp1250 = encoding::by_name("cp1250").unwrap();
        let opts = SaveOptions {
            encoding: cp1250,
            bom: false,
            ..Default::default()
        };
        let doc = |t: &str| {
            from_subs(vec![Sub {
                start: Time(0),
                end: Time(1000),
                text: t.into(),
            }])
        };
        assert_eq!(
            save_file(&doc("zażółć"), &p, Format::Srt, &opts).unwrap(),
            (cp1250, false)
        );
        assert_eq!(std::fs::read(&p).unwrap()[32..], *b"za\xbf\xf3\xb3\xe6\n\n");
        assert_eq!(
            save_file(&doc("zażółć ★"), &p, Format::Srt, &opts).unwrap(),
            (UTF_8, true)
        );
        let l = load_file(&p, &LoadOptions::default()).unwrap();
        assert_eq!(l.doc.event(0).unwrap().text, "zażółć ★");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Aegisub 3.5.1 writes LF everywhere. So does a new file here; one that was read keeps the
    /// line ending it has, in every format.
    #[test]
    fn a_saved_file_keeps_its_line_ending() {
        let opts = SaveOptions {
            bom: false,
            fps: Framerate::from_rational(25, 1, false).unwrap(),
            ..Default::default()
        };
        let load = |text: &str, ext: &str| {
            load_bytes(text.as_bytes(), Some(ext), &LoadOptions::default()).unwrap()
        };
        let cases = [
            ("srt", "1\n00:00:01,000 --> 00:00:02,000\none\ntwo\n\n"),
            ("vtt", "WEBVTT\n\n00:00:01.000 --> 00:00:02.000\none\n"),
            ("txt", "[10][20]one|two\n[30][40]three\n"),
            ("sub", "{1}{1}25\n{25}{50}one|two\n"),
            ("tmp", "0:00:01:one\n0:00:03:two\n"),
        ];
        for (ext, lf) in cases {
            for ending in ["\n", "\r\n"] {
                let text = lf.replace('\n', ending);
                let l = load(&text, ext);
                let out = String::from_utf8(save_bytes(&l.doc, l.format, &opts)).unwrap();
                assert_eq!(out, text, "{ext} with {ending:?}");
                // and so does what it is converted to
                let srt = String::from_utf8(save_bytes(&l.doc, Format::Srt, &opts)).unwrap();
                assert_eq!(srt.contains("\r\n"), ending == "\r\n", "{ext} as SRT");
                let ass = String::from_utf8(save_bytes(&l.doc, Format::Ass, &opts)).unwrap();
                assert_eq!(ass.contains("\r\n"), ending == "\r\n", "{ext} as ASS");
            }
        }
        // an ASS file's own lines stay as they are, and the ones added take its ending
        let ass = "[Script Info]\r\nScriptType: v4.00+\r\n\r\n[Events]\r\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\r\n";
        let mut l = load(ass, "ass");
        l.doc
            .push_event(Event::dialogue(Time(3000), Time(4000), "Default", "b"));
        let out = String::from_utf8(save_bytes(&l.doc, Format::Ass, &opts)).unwrap();
        assert!(out.starts_with(ass) && out.ends_with(",,b\r\n"), "{out:?}");
        assert!(!out.replace("\r\n", "").contains('\n'));
        // a new file: LF, whatever the platform
        let new = Document::new();
        for format in [Format::Ass, Format::Srt, Format::Mpl2, Format::Ttxt] {
            let out = String::from_utf8(save_bytes(&new, format, &opts)).unwrap();
            assert!(out.contains('\n') && !out.contains('\r'), "{format:?}");
        }
        assert!(!write_plain_text(&load(ass, "ass").doc).contains("\na\n"));
    }

    #[test]
    fn lossless_formats() {
        let opts = SaveOptions::default();
        let doc = |lines: &[&str]| {
            from_subs(
                lines
                    .iter()
                    .enumerate()
                    .map(|(k, t)| Sub {
                        start: Time(k as i64 * 1000),
                        end: Time(k as i64 * 1000 + 500),
                        text: t.to_string(),
                    })
                    .collect(),
            )
        };
        let srt = |lines: &[&str]| lossless(&doc(lines), Format::Srt, &opts);
        assert!(srt(&[r"{\an8}{\i1}a{\i0}\Nb", "", r"{\c&H0000FF&}red"]));
        assert!(!srt(&[r"{\pos(1,2)}a"]));
        assert!(!srt(&[r"a{note}"]));
        assert!(!srt(&[r"{\p1}m 0 0 l 1 1{\p0}"]));
        let mut d = doc(&["a", "b"]);
        d.event_mut(1).unwrap().actor = "Ann".into();
        assert!(!lossless(&d, Format::Srt, &opts));
        d.event_mut(1).unwrap().actor.clear();
        d.event_mut(1).unwrap().kind = EventKind::Comment;
        assert!(!lossless(&d, Format::Srt, &opts));
        assert!(lossless(&d, Format::Ass, &opts));
        // italics: of whole lines in MPL2, anywhere in SRT
        let part = doc(&[r"a {\i1}b"]);
        assert!(!lossless(&part, Format::Mpl2, &opts));
        assert!(lossless(&part, Format::Srt, &opts));
        assert!(lossless(&doc(&[r"{\i1}a\N{\i0}b"]), Format::Mpl2, &opts));

        // a conversion leaves what the format holds
        let mut d = doc(&[r"{\pos(1,2)\i1}a", "b", "c"]);
        d.event_mut(1).unwrap().kind = EventKind::Comment;
        d.event_mut(2).unwrap().style = "Signs".into();
        d.attach(true, "f.ttf", b"font");
        reduce(&mut d, Format::Srt, &opts);
        assert!(lossless(&d, Format::Srt, &opts) && d.attachments().is_empty());
        let texts: Vec<_> = d.events().iter().map(|e| e.event.text.as_str()).collect();
        assert_eq!(texts, [r"{\i1}a", "c"]);
    }

    #[test]
    fn a_read_only_file_is_left_alone() {
        let p = std::env::temp_dir().join(format!("fsf-ro-{}.srt", std::process::id()));
        std::fs::write(&p, "1\n00:00:01,000 --> 00:00:02,000\na\n").unwrap();
        let mut perm = std::fs::metadata(&p).unwrap().permissions();
        perm.set_readonly(true);
        std::fs::set_permissions(&p, perm.clone()).unwrap();
        let doc = load_file(&p, &LoadOptions::default()).unwrap().doc;
        let r = save_file(&doc, &p, Format::Srt, &SaveOptions::default());
        assert!(matches!(r, Err(Error::ReadOnly)));
        let e = replace_file(&p, b"x").unwrap_err();
        assert!(e.to_string().contains("read-only"), "{e}");
        #[allow(clippy::permissions_set_readonly_false)]
        perm.set_readonly(false);
        std::fs::set_permissions(&p, perm).unwrap();
        assert!(save_file(&doc, &p, Format::Srt, &SaveOptions::default()).is_ok());
        // neither save left its temp file beside the user's
        let stem = p.file_stem().unwrap().to_string_lossy().into_owned();
        let left: Vec<_> = std::fs::read_dir(std::env::temp_dir())
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with(&stem) && n.ends_with(".fs-tmp"))
            .collect();
        assert!(left.is_empty(), "{left:?}");
        std::fs::remove_file(p).ok();
    }

    #[test]
    fn detection() {
        assert_eq!(
            detect_format("[Script Info]\nTitle: x\n", None),
            Some(Format::Ass)
        );
        assert_eq!(
            detect_format("[Script Info]\nScriptType: v4.00\n[V4 Styles]\n", None),
            Some(Format::Ssa)
        );
        assert_eq!(
            detect_format("1\n00:00:01,000 --> 00:00:02,000\nx\n", None),
            Some(Format::Srt)
        );
        assert_eq!(
            detect_format("{0}{25}x\n{30}{50}y\n", None),
            Some(Format::MicroDvd)
        );
        assert_eq!(detect_format("[0][25]x\n", None), Some(Format::Mpl2));
        assert_eq!(
            detect_format("0:00:01:x\n00:00:05:y\n", None),
            Some(Format::Tmp)
        );
        assert_eq!(detect_format("hello", None), None);
        assert_eq!(
            detect_format("; made by hand\n\u{feff}[Script Info]\n", Some("txt")),
            Some(Format::Ass)
        );
        // the name only for an empty file
        assert_eq!(detect_format("hello", Some("srt")), None);
        assert_eq!(detect_format("\u{feff}\n", Some("srt")), Some(Format::Srt));
        let opts = LoadOptions::default();
        assert!(matches!(
            load_bytes(b"1\n00:00:01 --> later\nx\n", Some("srt"), &opts),
            Err(Error::Empty)
        ));
        assert!(matches!(
            load_bytes(b"hello", Some("ass"), &opts),
            Err(Error::UnknownFormat)
        ));
        assert_eq!(
            load_bytes(b"", Some("srt"), &opts)
                .unwrap()
                .doc
                .event_count(),
            0
        );
    }

    #[test]
    fn convert_srt_to_ass_and_back() {
        let srt = "1\r\n00:00:01,000 --> 00:00:02,000\r\n<i>Zażółć</i>\r\n\r\n";
        let l = load_bytes(srt.as_bytes(), Some("srt"), &LoadOptions::default()).unwrap();
        assert_eq!(l.format, Format::Srt);
        assert_eq!(l.doc.event_count(), 1);
        assert_eq!(l.doc.event(0).unwrap().text, r"{\i1}Zażółć");
        let out = save_bytes(
            &l.doc,
            Format::Srt,
            &SaveOptions {
                bom: false,
                ..Default::default()
            },
        );
        assert_eq!(String::from_utf8(out).unwrap(), srt);
    }

    #[test]
    fn ass_to_ssa_and_back() {
        let doc = Document::new();
        let ssa = save_bytes(
            &doc,
            Format::Ssa,
            &SaveOptions {
                bom: false,
                ..Default::default()
            },
        );
        let text = String::from_utf8(ssa).unwrap();
        assert!(text.contains("[V4 Styles]"));
        assert!(text.contains("TertiaryColour"));
        assert!(text.contains("Dialogue: Marked=0,"));
        let back = load_bytes(text.as_bytes(), None, &LoadOptions::default()).unwrap();
        assert_eq!(back.format, Format::Ssa);
        assert_eq!(back.doc.style("Default"), doc.style("Default"));
        assert_eq!(back.doc.event(0), doc.event(0));
    }

    #[test]
    fn ssa_and_ass_keep_attachments_and_upgrade() {
        let mut doc = Document::new();
        doc.attach(true, "a.ttf", b"font bytes");
        doc.attach(false, "b.png", b"png");
        let opts = SaveOptions {
            bom: false,
            ..Default::default()
        };
        let save = |d: &Document, f| String::from_utf8(save_bytes(d, f, &opts)).unwrap();
        let ssa = save(&doc, Format::Ssa);
        let ssa_doc = load_bytes(ssa.as_bytes(), None, &LoadOptions::default())
            .unwrap()
            .doc;
        assert_eq!(ssa_doc.attachments(), doc.attachments());
        assert_eq!(
            ssa_doc.attachment_data(true, "a_0.ttf").unwrap(),
            b"font bytes"
        );
        // as it is when it stays SSA
        assert_eq!(save(&ssa_doc, Format::Ssa), ssa);
        // and ASS again when saved as ASS
        let ass = save(&ssa_doc, Format::Ass);
        assert!(ass.contains("[V4+ Styles]") && ass.contains("ScriptType: v4.00+"));
        let back = load_bytes(ass.as_bytes(), None, &LoadOptions::default()).unwrap();
        assert_eq!(back.format, Format::Ass);
        assert_eq!(back.doc.style("Default"), doc.style("Default"));
        assert_eq!(back.doc.event(0), doc.event(0));
        assert_eq!(back.doc.attachments(), doc.attachments());
        assert!(
            !ass.contains("\n\n\n") && !ass.contains("\r\n\r\n\r\n"),
            "{ass}"
        );
    }

    #[test]
    fn converting_keeps_comments_and_other_sections() {
        let ass = "[Script Info]\n; a comment\nTitle: t\nScriptType: v4.00+\n\n\
            [Aegisub Project Garbage]\nActive Line: 1\n\n\
            [V4+ Styles]\nFormat: Name, Fontname, Fontsize\nStyle: Default,Arial,20\n\n\
            [Events]\nFormat: Layer, Start, End, Style, Text\n\
            ; kept\nDialogue: 0,0:00:01.00,0:00:02.00,Default,a,b\n\n\
            [Aegisub Extradata]\nData: 0,k,ev\n\n[Mine]\nanything\n";
        let doc = Document::parse(ass);
        let opts = SaveOptions {
            bom: false,
            ..Default::default()
        };
        let ssa = String::from_utf8(save_bytes(&doc, Format::Ssa, &opts)).unwrap();
        for kept in [
            "; a comment\n",
            "[Aegisub Project Garbage]\nActive Line: 1\n",
            "; kept\nDialogue: Marked=0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a,b\n",
            "[Aegisub Extradata]\nData: 0,k,ev\n",
            "[Mine]\nanything\n",
            "[V4 Styles]\n",
            "ScriptType: v4.00\n",
        ] {
            assert!(ssa.contains(kept), "{kept:?} missing in\n{ssa}");
        }
        assert!(!ssa.contains("[V4+ Styles]"));
        // the line keeps its id through the conversion
        let ids = |d: &Document| d.events().iter().map(|e| e.id).collect::<Vec<_>>();
        assert_eq!(ids(&convert(&doc, AssVersion::Ssa)), ids(&doc));
    }

    #[test]
    fn the_styles_section_decides_between_ssa_and_ass() {
        // a ScriptType left over from a conversion must not make the next save convert the file
        let text = "[Script Info]\nScriptType: v4.00\n\n[V4+ Styles]\n\
            Format: Name, Fontname, Fontsize, Underline\nStyle: Default,Arial,20,-1\n\n\
            [Events]\nFormat: Layer, Start, End, Style, Text\n\
            Dialogue: 3,0:00:01.00,0:00:02.00,Default,a\n";
        let l = load_bytes(text.as_bytes(), Some("ssa"), &LoadOptions::default()).unwrap();
        assert_eq!(l.format, Format::Ass);
        let opts = SaveOptions {
            bom: false,
            ..Default::default()
        };
        assert_eq!(save_bytes(&l.doc, l.format, &opts), text.as_bytes());
        let forced = LoadOptions {
            format: Some(Format::Ssa),
            ..LoadOptions::default()
        };
        let l = load_bytes(text.as_bytes(), None, &forced).unwrap();
        assert_eq!(l.format, Format::Ass);
    }
}
