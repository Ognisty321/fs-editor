//! `[Aegisub Extradata]`: data a script's lines refer to by id (a templater's state, folds).
//!
//! An entry is a line `Data: id,key,value` of the section, the key and the value encoded; a
//! line refers to entries by the ids before its text (`{=1=2}`, [`crate::Event::extradata`]).
//! The section's lines are kept as the file has them; this module reads what is needed of
//! them and takes out the entries no line refers to any more ([`clean`]).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::ass::{Document, SectionBody, SectionKind};
use crate::text::RawLine;

/// A `Data:` line of the section: the entry's id, then its key and its value as the file has
/// them, still encoded (the value with the letter that says how before it).
pub fn data_line(line: &str) -> Option<(u32, &str, &str)> {
    let mut fields = line.strip_prefix("Data:")?.trim_start().splitn(3, ',');
    let (id, key, value) = (fields.next()?, fields.next()?, fields.next()?);
    Some((id.trim().parse().ok()?, key, value))
}

/// Aegisub's `inline_string_decode`: `#XX` is the byte of that hex number. Bytes, as a script
/// can store any (`luabins`).
pub fn inline_decode(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'#'
            && i + 2 < b.len()
            && b[i + 1].is_ascii_hexdigit()
            && b[i + 2].is_ascii_hexdigit()
        {
            out.push(u8::from_str_radix(&s[i + 1..i + 3], 16).unwrap_or(b'#'));
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    out
}

/// Aegisub's `AssFile::CleanExtradata`, which it runs before it saves a script: the entries no
/// line refers to are taken out, and a line's ids are put right where they name an entry that
/// is not there or two entries of one key (the later one is kept, the ids in order). The
/// section goes with its last entry, as Aegisub writes none then. A script with no entries is
/// left as it is, ids and all. True when the script changed.
///
/// Aegisub looks an id up with `lower_bound` and takes what it finds, so that an id with no
/// entry stands for the entry with the next id above it, which a line then gets in its place.
/// That is not followed: here an id is its own entry or none.
pub fn clean(doc: &mut Document) -> bool {
    let Some(at) = (doc.sections.iter()).position(|s| s.kind == SectionKind::Extradata) else {
        return false;
    };
    let SectionBody::Raw(lines) = &doc.sections[at].body else {
        return false;
    };
    // each entry's key; of an id the section has twice, the first, which is the one found
    let mut keys: HashMap<u32, Vec<u8>> = HashMap::new();
    for line in lines {
        if let Some((id, key, _)) = data_line(&line.text) {
            keys.entry(id).or_insert_with(|| inline_decode(key));
        }
    }
    if keys.is_empty() {
        return false;
    }
    let mut used: HashSet<u32> = HashSet::new();
    let mut put_right: Vec<(usize, Vec<u32>)> = Vec::new();
    for (i, e) in doc.events().iter().enumerate() {
        let ids = &e.event.extradata;
        if ids.is_empty() {
            continue;
        }
        // the id of each key the line has data of
        let mut found: Vec<(&[u8], u32)> = Vec::with_capacity(ids.len());
        for id in ids {
            let Some(key) = keys.get(id) else { continue };
            match found.iter_mut().find(|(k, _)| *k == key.as_slice()) {
                Some(of_key) => of_key.1 = *id,
                None => found.push((key, *id)),
            }
        }
        used.extend(found.iter().map(|f| f.1));
        if found.len() != ids.len() {
            let mut ids: Vec<u32> = found.iter().map(|f| f.1).collect();
            ids.sort_unstable();
            put_right.push((i, ids));
        }
    }
    let unused = |l: &RawLine| data_line(&l.text).is_some_and(|(id, ..)| !used.contains(&id));
    let entries_go = lines.iter().any(unused);
    let changed = entries_go || !put_right.is_empty();
    for (i, ids) in put_right {
        Arc::make_mut(&mut doc.event_entries_mut()[i])
            .event
            .extradata = ids;
    }
    if !entries_go {
        return changed;
    }
    let SectionBody::Raw(lines) = &mut Arc::make_mut(&mut doc.sections[at]).body else {
        return changed;
    };
    lines.retain(|l| !unused(l));
    if lines.iter().all(|l| l.text.trim().is_empty()) {
        doc.sections.remove(at);
        // the blank line that set the section apart from the one before goes with it
        if at == doc.sections.len()
            && let Some(last) = doc.sections.last_mut()
            && let Some(trailing) = crate::ass::section_trailing_mut(&mut Arc::make_mut(last).body)
            && trailing.last().is_some_and(|l| l.text.trim().is_empty())
        {
            trailing.pop();
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEAD: &str = "[Script Info]\r\nScriptType: v4.00+\r\n\r\n[Events]\r\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\n";

    fn script(lines: &str, data: &str) -> String {
        format!("{HEAD}{lines}\r\n[Aegisub Extradata]\r\n{data}")
    }

    #[test]
    fn data_lines_are_read_as_the_file_has_them() {
        assert_eq!(
            data_line("Data: 7,key,evalue, with a comma"),
            Some((7, "key", "evalue, with a comma"))
        );
        assert_eq!(data_line("Data:12,a#2Cb,u!!"), Some((12, "a#2Cb", "u!!")));
        for other in [
            "",
            "; Data: 1,k,ev",
            "Data: x,k,ev",
            "Data: 1,k",
            "data: 1,k,ev",
            "Data: -1,k,ev",
        ] {
            assert_eq!(data_line(other), None, "{other}");
        }
        assert_eq!(inline_decode("a#2Cb#3Ac#23d#0Ae#"), b"a,b:c#d\ne#");
        assert_eq!(inline_decode("za#C5#BC#zz"), "zaż#zz".as_bytes());
        assert_eq!(inline_decode("#FF#00a"), b"\xFF\0a");
    }

    /// A script whose entries are all referred to is left as it is, to the byte.
    #[test]
    fn a_script_with_nothing_to_clean_stays_as_it_is() {
        let src = script(
            "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{=2=1}a\r\nComment: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{=3}b\r\n",
            "Data: 1,k,e1\r\nData: 2,other,e2\r\nData: 3,k,e3\r\n",
        );
        let mut d = Document::parse(&src);
        let before = d.clone();
        assert!(!clean(&mut d));
        assert!(
            d.sections
                .iter()
                .zip(&before.sections)
                .all(|(a, b)| Arc::ptr_eq(a, b))
        );
        assert_eq!(d.to_ass_string(), src);
        // no entries at all: the ids are left to whoever wrote them
        let src = format!("{HEAD}Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{{=5}}a\r\n");
        for src in [
            src.clone(),
            format!("{src}\r\n[Aegisub Extradata]\r\n; nothing\r\n"),
        ] {
            let mut d = Document::parse(&src);
            assert!(!clean(&mut d));
            assert_eq!(d.to_ass_string(), src);
        }
    }

    #[test]
    fn entries_no_line_refers_to_go() {
        let src = script(
            "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{=2}a\r\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,plain\r\n",
            "Data: 1,k,e1\r\n; a note\r\nData: 2,k,e2\r\nData: 9,gone,uabc\r\n",
        );
        let mut d = Document::parse(&src);
        assert!(clean(&mut d));
        let out = d.to_ass_string();
        assert_eq!(
            out,
            src.replace("Data: 1,k,e1\r\n", "")
                .replace("Data: 9,gone,uabc\r\n", "")
        );
        // the lines were not touched: they are written as the file had them
        assert!(d.events().iter().all(|e| e.orig.is_some()));
        assert!(!clean(&mut d));
    }

    #[test]
    fn a_line_s_ids_are_put_right() {
        // an id with no entry; two entries of one key (the later id is kept); an id twice
        let src = script(
            "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{=1=4}a\r\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{=3=1=2}b\r\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{=5=5}c\r\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{=8}d\r\n",
            "Data: 1,k,e1\r\nData: 2,other,e2\r\nData: 3,k,e3\r\nData: 5,k,e5\r\nData: 6,k,e6\r\n",
        );
        let mut d = Document::parse(&src);
        assert!(clean(&mut d));
        let ids: Vec<&[u32]> = d
            .events()
            .iter()
            .map(|e| e.event.extradata.as_slice())
            .collect();
        // 4 and 8 name nothing, and are not taken for the entries above them (5, none)
        assert_eq!(ids, [&[1][..], &[1, 2], &[5], &[]]);
        let out = d.to_ass_string();
        assert!(out.contains(",,{=1}a\r\n") && out.contains(",,{=1=2}b\r\n"));
        assert!(out.contains(",,{=5}c\r\n") && out.contains(",,d\r\n"));
        // 3 lost its line to 1, 6 never had one
        assert!(out.ends_with(
            "[Aegisub Extradata]\r\nData: 1,k,e1\r\nData: 2,other,e2\r\nData: 5,k,e5\r\n"
        ));
        assert!(!clean(&mut d));
    }

    /// With its last entry the section goes, and the blank line before it: the script ends as
    /// one Aegisub writes without extradata.
    #[test]
    fn the_section_goes_with_its_last_entry() {
        let line = "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\r\n";
        let mut d = Document::parse(&script(line, "Data: 1,k,e1\r\n\r\n"));
        assert!(clean(&mut d));
        assert_eq!(d.to_ass_string(), format!("{HEAD}{line}"));
        // not when something else is in it, nor the blank line of a section that follows
        let mut d = Document::parse(&script(line, "; kept\r\nData: 1,k,e1\r\n"));
        assert!(clean(&mut d));
        assert!(
            d.to_ass_string()
                .ends_with("[Aegisub Extradata]\r\n; kept\r\n")
        );
        let src = script(
            line,
            "Data: 1,k,e1\r\n\r\n[Aegisub Project Garbage]\r\nA: b\r\n",
        );
        let mut d = Document::parse(&src);
        assert!(clean(&mut d));
        assert_eq!(
            d.to_ass_string(),
            format!("{HEAD}{line}\r\n[Aegisub Project Garbage]\r\nA: b\r\n")
        );
    }
}
