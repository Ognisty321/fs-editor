//! libass's copy of a script, kept in step with the document by the lines that changed.
//!
//! libass takes a script as text, and a heavily typeset one is a hundred megabytes to write
//! and to read again after every edit (0.3 s of a script of 58 MB, 0.7 s of one of 155 MB,
//! before the first frame elsewhere shows). Its events, though, are plain values in an array
//! that it also fills block by block from a Matroska stream (`ass_process_chunk`). So the
//! script it has read is brought up to date by handing it the changed lines as such blocks and
//! putting them where the old ones were ([`Held::change`]).
//!
//! What is drawn has to be what reading the whole script again draws. A script is therefore
//! only kept up this way while its lines are known to be libass's events one for one, which
//! is checked against what libass read ([`held`]); a line is only handed over when it is
//! written the plain way, so that what libass makes of it is beyond doubt; and a change to
//! anything but the lines (a style, the script's properties, the fields the lines are in) is
//! a script read anew.

use std::collections::HashMap;
use std::sync::Arc;

use fs_core::ass::{Section, SectionBody, event_line, is_format_line};
use fs_core::model::EventField;
use fs_core::text::RawLine;
use fs_core::{AssVersion, Document, EventEntry, EventId, EventKind, SectionKind, Time};
use fs_media::{FreshEvent, SubtitleRenderer};

/// Whether libass makes an event of the line.
fn shows(e: &EventEntry) -> bool {
    e.event.kind == EventKind::Dialogue
}

/// The lines libass makes events of.
fn shown(doc: &Document) -> impl Iterator<Item = &Arc<EventEntry>> {
    doc.events().iter().filter(|e| shows(e))
}

/// The fields a Matroska block's line is in are those of a plain ASS script: only a script
/// whose lines are in them can be handed over line by line.
fn plain_format(doc: &Document) -> bool {
    let plain = EventField::default_format(AssVersion::Ass);
    doc.version() == AssVersion::Ass
        && (doc.events_section())
            .is_some_and(|s| s.format.as_ref().is_none_or(|f| f.fields == plain))
}

/// A `Format:` line before the event, which it and the lines after it would be in.
fn changes_fields(e: &EventEntry) -> bool {
    e.leading.iter().any(is_format_line)
}

/// A time as the writer spells it, which libass reads back to the same: in ms.
fn written_ms(t: Time) -> i64 {
    t.round_cs().0.max(0)
}

/// Of each of a document's events, its place among the lines libass has; -1 of one it has not.
fn places(doc: &Document) -> Option<Vec<i32>> {
    let mut next = 0i32;
    (doc.events().iter())
        .map(|e| {
            if !shows(e) {
                return Some(-1);
            }
            next = next.checked_add(1)?;
            Some(next - 1)
        })
        .collect()
}

/// The document libass's whole script was read from, its lines known to be libass's events one
/// for one in their order: a later document is had from it by [`Held::change`].
pub(crate) struct Held {
    doc: Document,
    /// [`places`] of `doc`, which tell where a changed line is without a look at the others.
    places: Vec<i32>,
}

/// What a later document is had from, if libass, which has just read `doc` whole, made of its
/// lines what the document has. It did not when it read a line its own way (a time spelled
/// otherwise, a line short of fields, a `Dialogue:` line outside the events), which shows in
/// how many events it has or in their times.
pub(crate) fn held(doc: &Document, ass: &SubtitleRenderer) -> Option<Held> {
    if !plain_format(doc) || doc.events().iter().any(|e| changes_fields(e)) {
        return None;
    }
    let (starts, durations): (Vec<i64>, Vec<i64>) = shown(doc)
        .map(|e| {
            let start = written_ms(e.event.start);
            (start, written_ms(e.event.end) - start)
        })
        .unzip();
    let places = places(doc)?;
    ass.events_are(&starts, &durations).then(|| Held {
        doc: doc.clone(),
        places,
    })
}

/// The lines libass is to read: each one's times and where its text is.
pub(crate) struct Fresh {
    pub(crate) events: Vec<FreshEvent>,
    pub(crate) text: Vec<u8>,
    /// The most bytes of text wanted.
    limit: usize,
}

impl Fresh {
    fn within(limit: usize) -> Self {
        Fresh {
            events: Vec::new(),
            text: Vec::new(),
            limit,
        }
    }

    /// Adds the line of `e` as libass reads it out of a script. None when it is not written
    /// the plain way (what libass makes of such a one, only reading the script tells), or
    /// when the lines are more than was wanted.
    fn push(&mut self, e: &EventEntry, fmt: &[EventField]) -> Option<()> {
        if changes_fields(e) {
            return None;
        }
        let line = event_line(e, fmt);
        // the line's kind as libass asks for it, to the letter
        let fields = line.strip_prefix("Dialogue:")?;
        let mut fields = fields.trim_start_matches([' ', '\t']).splitn(4, ',');
        let (layer, start, end) = (fields.next()?, fields.next()?, fields.next()?);
        let rest = fields.next()?;
        let (start, end) = (plain_time(start)?, plain_time(end)?);
        let begin = self.text.len();
        // a block of a Matroska stream: its number in the stream (given by its place instead),
        // the layer, and the fields from the style on
        self.text.extend_from_slice(b"0,");
        self.text.extend_from_slice(layer.as_bytes());
        self.text.push(b',');
        self.text.extend_from_slice(rest.as_bytes());
        self.events.push(FreshEvent {
            start_ms: start,
            duration_ms: end - start,
            begin,
            end: self.text.len(),
        });
        (self.text.len() <= self.limit).then_some(())
    }
}

/// A time written the plain way, `H:MM:SS.cc` in digits, in ms as libass reads it.
fn plain_time(field: &str) -> Option<i64> {
    let (h, rest) = field.trim_matches([' ', '\t']).split_once(':')?;
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let b = rest.as_bytes();
    if b.len() != 8 || b[2] != b':' || b[5] != b'.' || h.len() > 7 {
        return None;
    }
    let number = |s: &str| s.parse::<i64>().ok().filter(|_| digits(s));
    let (h, m) = (number(h)?, number(&rest[..2])?);
    let (s, cs) = (number(&rest[3..5])?, number(&rest[6..])?);
    Some(((h * 60 + m) * 60 + s) * 1000 + cs * 10)
}

/// What brings the script libass holds up to a later document.
pub(crate) enum Change {
    /// Its lines are the same.
    None,
    /// The shown lines at these places were changed.
    Replaced { at: Vec<i32>, fresh: Fresh },
    /// Lines came, went or moved. Where each shown line of the later document comes from: its
    /// place among the earlier one's, or of a negative number `n` the fresh line `-n - 1`.
    Rearranged { from: Vec<i32>, fresh: Fresh },
}

impl Change {
    /// Made in the script `ass` holds. False, with that script as it was, when libass will
    /// not have one of the lines.
    pub(crate) fn apply(&self, ass: &mut SubtitleRenderer) -> bool {
        match self {
            Change::None => true,
            Change::Replaced { at, fresh } => ass.replace_events(at, &fresh.events, &fresh.text),
            Change::Rearranged { from, fresh } => {
                ass.rearrange_events(from, &fresh.events, &fresh.text)
            }
        }
    }
}

/// A line with nothing on it, which libass passes over wherever it is.
fn blank(l: &RawLine) -> bool {
    l.text.trim().is_empty()
}

/// A section libass makes nothing of, wherever in the script it is: `[Aegisub Extradata]`.
/// libass does not know its header, so it reads the section's lines as more lines of the
/// section before, and there a `Data:` line, a comment and a blank line are nothing to it.
fn nothing_to_libass(s: &Section) -> bool {
    let SectionBody::Raw(lines) = &s.body else {
        return false;
    };
    s.kind == SectionKind::Extradata
        && lines.iter().all(|l| {
            let line = l.text.trim_start();
            line.is_empty() || line.starts_with("Data:") || line.starts_with(';')
        })
}

/// Whether two documents are one script to libass but for the lines of their events: the same
/// sections in the same order, apart from those libass does not get (the attachments) or
/// makes nothing of (the extradata, which a script's macro or a save changes).
fn same_but_lines(old: &Document, new: &Document) -> bool {
    fn read(d: &Document) -> impl Iterator<Item = &Arc<Section>> {
        (d.sections.iter())
            .filter(|s| !matches!(s.kind, SectionKind::Fonts | SectionKind::Graphics))
    }
    fn told(lines: &[RawLine]) -> impl Iterator<Item = &RawLine> {
        lines.iter().filter(|l| !blank(l))
    }
    let events = |d: &Document| {
        let first = d.sections.iter().find(|s| s.kind == SectionKind::Events);
        first.map(Arc::as_ptr)
    };
    let (old_events, new_events) = (events(old), events(new));
    let same = |a: &Arc<Section>, b: &Arc<Section>| {
        if Arc::ptr_eq(a, b) {
            return true;
        }
        // the events' own section, with other lines in it
        let lines = Some(Arc::as_ptr(a)) == old_events && Some(Arc::as_ptr(b)) == new_events;
        match (&a.body, &b.body) {
            (SectionBody::Events(p), SectionBody::Events(q)) if lines => {
                a.header == b.header
                    && p.format == q.format
                    && p.pre_format == q.pre_format
                    && told(&p.trailing).eq(told(&q.trailing))
            }
            _ => false,
        }
    };
    if old.preamble != new.preamble {
        return false;
    }
    let (mut a, mut b) = (read(old).peekable(), read(new).peekable());
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return true,
            (Some(x), Some(y)) if same(x, y) => {
                a.next();
                b.next();
            }
            (Some(x), _) if nothing_to_libass(x) => {
                a.next();
            }
            (_, Some(y)) if nothing_to_libass(y) => {
                b.next();
            }
            _ => return false,
        }
    }
}

/// libass gets a line's fields as they are written, and nothing of what is around the line.
fn same_line(x: &Arc<EventEntry>, y: &Arc<EventEntry>) -> bool {
    Arc::ptr_eq(x, y) || (x.event == y.event && x.orig == y.orig)
}

impl Held {
    /// Gives up the document, whose lines may be held by nothing else by now.
    pub(crate) fn let_go(self) {
        crate::free::document(self.doc);
    }

    /// What brings libass's script up to `new`, in no more than `limit` bytes of lines for it
    /// to read. None when only reading the script does: something other than the lines
    /// differs, a changed line is not written the plain way, or the lines are more than that.
    pub(crate) fn change(&self, new: &Document, limit: usize) -> Option<Change> {
        let old = &self.doc;
        if !same_but_lines(old, new) || !plain_format(new) {
            return None;
        }
        let (a, b) = (old.events(), new.events());
        if std::ptr::eq(a, b) {
            return Some(Change::None);
        }
        let fmt = EventField::default_format(AssVersion::Ass);
        if let Some(change) = self.changed_in_place(b, &fmt, limit) {
            return change;
        }
        if new.events().iter().any(|e| changes_fields(e)) {
            return None;
        }
        let (a, b): (Vec<_>, Vec<_>) = (shown(old).collect(), shown(new).collect());
        let mut fresh = Fresh::within(limit);
        // the lines both have at the start and at the end, whatever is in them
        let head = (a.iter().zip(&b)).take_while(|(x, y)| x.id == y.id).count();
        let tail = (a[head..].iter().rev())
            .zip(b[head..].iter().rev())
            .take_while(|(x, y)| x.id == y.id)
            .count();
        // between them, the lines are found by their ids
        let between: HashMap<EventId, usize> = (a[head..a.len() - tail].iter().enumerate())
            .map(|(i, e)| (e.id, head + i))
            .collect();
        let mut from = Vec::with_capacity(b.len());
        for (j, y) in b.iter().enumerate() {
            let was = if j < head {
                Some(j)
            } else if j >= b.len() - tail {
                Some(a.len() - (b.len() - j))
            } else {
                between.get(&y.id).copied()
            };
            match was {
                Some(i) if same_line(a[i], y) => from.push(i32::try_from(i).ok()?),
                _ => {
                    fresh.push(y, &fmt)?;
                    from.push(-i32::try_from(fresh.events.len()).ok()?);
                }
            }
        }
        Some(Change::Rearranged { from, fresh })
    }

    /// The change when `new` has the same lines in the same places, shown or not as they
    /// were, which is what most edits leave: the lines that differ are other entries, found
    /// without a look into the hundreds of thousands that are not. The outer None when lines
    /// came, went, moved or changed their kind.
    fn changed_in_place(
        &self,
        new: &[Arc<EventEntry>],
        fmt: &[EventField],
        limit: usize,
    ) -> Option<Option<Change>> {
        let old = self.doc.events();
        if old.len() != new.len() {
            return None;
        }
        let (mut at, mut fresh) = (Vec::new(), Fresh::within(limit));
        for (i, (x, y)) in old.iter().zip(new).enumerate() {
            if Arc::ptr_eq(x, y) {
                continue;
            }
            if x.id != y.id || shows(x) != shows(y) {
                return None;
            }
            if changes_fields(y) {
                return Some(None);
            }
            if shows(y) && !same_line(x, y) {
                if fresh.push(y, fmt).is_none() {
                    return Some(None);
                }
                at.push(self.places[i]);
            }
        }
        Some(Some(match at.is_empty() {
            true => Change::None,
            false => Change::Replaced { at, fresh },
        }))
    }

    /// What a still later document is had from, once `change` has brought libass's script up
    /// to `new`.
    pub(crate) fn brought_to(self, new: &Document, change: &Change) -> Option<Held> {
        let places = match change {
            Change::None | Change::Replaced { .. } => self.places,
            Change::Rearranged { .. } => places(new)?,
        };
        Some(Held {
            doc: new.clone(),
            places,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEAD: &str = "[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize\nStyle: Default,Arial,40\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";

    fn doc(lines: &str) -> Document {
        Document::parse(&format!("{HEAD}{lines}"))
    }

    /// `doc` as libass's script, taken to be what libass read of it.
    fn held_of(doc: &Document) -> Held {
        Held {
            doc: doc.clone(),
            places: places(doc).unwrap(),
        }
    }

    fn change(old: &Document, new: &Document) -> Option<Change> {
        held_of(old).change(new, usize::MAX)
    }

    /// The lines of a change as libass gets them.
    fn lines(fresh: &Fresh) -> Vec<(i64, i64, &str)> {
        (fresh.events.iter())
            .map(|e| {
                let text = std::str::from_utf8(&fresh.text[e.begin..e.end]).unwrap();
                (e.start_ms, e.duration_ms, text)
            })
            .collect()
    }

    #[test]
    fn times_are_read_as_libass_reads_them() {
        assert_eq!(plain_time("0:00:01.50"), Some(1500));
        assert_eq!(plain_time(" 1:02:03.04\t"), Some(3_723_040));
        assert_eq!(
            plain_time("123:59:59.99"),
            Some(123 * 3_600_000 + 3_599_990)
        );
        // spelled another way: libass's own reading is not guessed at
        for other in [
            "0:00:01.5",
            "0:00:01.500",
            "0:0:01.50",
            "00:01.50",
            "-0:00:01.50",
            "0:00:01,50",
            "0:00:+1.50",
            "",
        ] {
            assert_eq!(plain_time(other), None, "{other}");
        }
        assert_eq!(written_ms(Time(1234)), 1230);
        assert_eq!(written_ms(Time(1235)), 1240);
        assert_eq!(written_ms(Time(-5)), 0);
    }

    #[test]
    fn a_changed_line_is_a_block_of_its_fields() {
        let old = doc(
            "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,one\nComment: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,note\nDialogue: 3,0:00:03.00,0:00:04.50,Default,A,1,2,3,fx,two, with a comma\n",
        );
        assert_eq!(held_of(&old).places, [0, -1, 1]);
        assert!(matches!(change(&old, &old.clone()), Some(Change::None)));
        // the second shown line's text and end, with the comment between them left alone
        let mut new = old.clone();
        let e = new.event_mut(2).unwrap();
        e.text = "{\\b1}TWO".into();
        e.end = Time(5000);
        let Some(Change::Replaced { at, fresh }) = change(&old, &new) else {
            panic!("a line replaced");
        };
        assert_eq!(at, [1]);
        assert_eq!(
            lines(&fresh),
            [(3000, 2000, "0,3,Default,A,1,2,3,fx,{\\b1}TWO")]
        );
        // no more of it than was wanted
        let block = "0,3,Default,A,1,2,3,fx,{\\b1}TWO".len();
        assert!(held_of(&old).change(&new, block).is_some());
        assert!(held_of(&old).change(&new, block - 1).is_none());
        // the places stay as they were for the next change
        let change = change(&old, &new).unwrap();
        let later = held_of(&old).brought_to(&new, &change).unwrap();
        assert_eq!(later.places, [0, -1, 1]);
        assert!(matches!(later.change(&new, 0), Some(Change::None)));
        // the same content in an entry of its own is no change
        let mut copy = old.clone();
        copy.event_mut(0).unwrap().text = "one".into();
        assert!(matches!(self::change(&old, &copy), Some(Change::None)));
        // a comment's text is nothing libass reads
        let mut note = old.clone();
        note.event_mut(1).unwrap().text = "another".into();
        assert!(matches!(self::change(&old, &note), Some(Change::None)));
    }

    #[test]
    fn lines_that_come_go_and_move_keep_the_rest() {
        let old = doc(
            "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\nDialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,b\nDialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,c\nDialogue: 0,0:00:04.00,0:00:05.00,Default,,0,0,0,,d\n",
        );
        let rearranged = |new: &Document| match change(&old, new) {
            Some(Change::Rearranged { from, fresh }) => {
                let texts: Vec<String> = lines(&fresh).iter().map(|l| l.2.to_string()).collect();
                (from, texts)
            }
            _ => panic!("lines rearranged"),
        };
        // b becomes a comment: gone for libass, and the places after it are others
        let mut new = old.clone();
        new.event_mut(1).unwrap().kind = EventKind::Comment;
        assert_eq!(rearranged(&new), (vec![0, 2, 3], vec![]));
        let gone = change(&old, &new).unwrap();
        let later = held_of(&old).brought_to(&new, &gone).unwrap();
        assert_eq!(later.places, [0, -1, 1, 2]);
        // a line is put in after a, and d changes
        let mut new = old.clone();
        let mut e = new.event(0).unwrap().clone();
        e.text = "new".into();
        let entry = new.new_entry(e);
        new.event_entries_mut().insert(1, entry);
        new.event_mut(4).unwrap().text = "D".into();
        let (from, texts) = rearranged(&new);
        assert_eq!(from, [0, -1, 1, 2, -2]);
        assert_eq!(texts, ["0,0,Default,,0,0,0,,new", "0,0,Default,,0,0,0,,D"]);
        // the lines turned round
        let mut new = old.clone();
        new.event_entries_mut().reverse();
        assert_eq!(rearranged(&new), (vec![3, 2, 1, 0], vec![]));
        // all of them gone
        let mut new = old.clone();
        new.retain_events(|_| false);
        assert_eq!(rearranged(&new), (vec![], vec![]));
    }

    /// The extradata is nothing libass reads: its entries come and go, with a macro or a
    /// save, and the script libass holds stays.
    #[test]
    fn extradata_that_comes_and_goes_is_no_script_read_anew() {
        let line = "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{=1}a\n";
        let old = doc(&format!(
            "{line}\n[Aegisub Extradata]\nData: 1,k,ev\nData: 2,l,ew\n"
        ));
        // an entry out
        let mut new = old.clone();
        assert!(fs_core::extradata::clean(&mut new));
        assert!(new.to_ass_string().ends_with("Data: 1,k,ev\n"));
        assert!(matches!(change(&old, &new), Some(Change::None)));
        assert!(matches!(change(&new, &old), Some(Change::None)));
        // the line's id off it: the section goes, and the blank line before it
        let mut none = old.clone();
        none.event_mut(0).unwrap().extradata.clear();
        assert!(fs_core::extradata::clean(&mut none));
        assert!(none.to_ass_string().ends_with(",,a\n"));
        let Some(Change::Replaced { at, fresh }) = change(&old, &none) else {
            panic!("a line replaced");
        };
        assert_eq!(
            (at, lines(&fresh)),
            (vec![0], vec![(1000, 1000, "0,0,Default,,0,0,0,,a")])
        );
        // and comes: the line as the script with the section has it
        let Some(Change::Replaced { fresh, .. }) = change(&none, &old) else {
            panic!("a line replaced");
        };
        assert_eq!(lines(&fresh), [(1000, 1000, "0,0,Default,,0,0,0,,{=1}a")]);
        // a line of the section libass would read is another matter
        let odd = doc(&format!(
            "{line}\n[Aegisub Extradata]\nData: 1,k,ev\n{line}"
        ));
        assert!(change(&odd, &old).is_none() && change(&old, &odd).is_none());
    }

    #[test]
    fn what_is_not_a_line_s_change_is_a_script_read_anew() {
        let old = doc("Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\n");
        // a script property, a style
        let mut new = old.clone();
        new.set_info("PlayResX", "1280");
        assert!(change(&old, &new).is_none());
        // the same text parsed again: other sections, though equal
        let again = doc("Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\n");
        assert!(change(&old, &again).is_none());
        // a line whose time the file spells its own way, changed elsewhere
        let odd = doc("Dialogue: 0,0:00:01.5,0:00:02.00,Default,,0,0,0,,a\n");
        let mut new = odd.clone();
        new.event_mut(0).unwrap().text = "b".into();
        assert!(change(&odd, &new).is_none());
        // a line that is not `Dialogue:` to the letter
        let odd = doc("dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\n");
        let mut new = odd.clone();
        new.event_mut(0).unwrap().text = "b".into();
        assert!(change(&odd, &new).is_none());
        // fields in another order
        let other = Document::parse(
            "[Script Info]\nScriptType: v4.00+\n\n[Events]\nFormat: Layer, Start, End, Style, Text\nDialogue: 0,0:00:01.00,0:00:02.00,Default,a\n",
        );
        let mut new = other.clone();
        new.event_mut(0).unwrap().text = "b".into();
        assert!(change(&other, &new).is_none());
    }
}
