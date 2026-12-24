//! What a file in a simple format holds and its save does not write back, for a message: the
//! editor keeps the lines of such a file, and writes the rest of it anew.

use std::collections::BTreeSet;

use fs_core::tags::{Block, Line};

use crate::{Format, Loaded, SaveOptions, encoding, has_visible_text, lossless, markup, simple};

/// The parts of a file (`bytes`, read as `loaded`) that a save in its own format leaves out, each
/// named as a message lists it. ASS and SSA lose nothing.
pub fn lost_on_save(bytes: &[u8], loaded: &Loaded, opts: &SaveOptions) -> Vec<String> {
    let format = loaded.format;
    if format.is_ass() {
        return Vec::new();
    }
    let (source, _) = encoding::decode(bytes, Some(loaded.encoding));
    let mut lost = match format {
        Format::Vtt => simple::vtt_extras(&source),
        Format::Srt if simple::srt_has_positions(&source) => {
            vec!["the positions after the times".to_string()]
        }
        Format::MicroDvd => simple::microdvd_dropped_codes(&source),
        _ => Vec::new(),
    };
    if matches!(format, Format::Srt | Format::Vtt) {
        let tags = markup::vtt_own_tags(&source);
        if !tags.is_empty() {
            lost.push(format!("the tags {}", tags.join(", ")));
        }
    }

    let holds = |name: &str| match format {
        Format::Vtt => matches!(name, "i" | "b" | "u" | "an" | "a" | "r"),
        Format::Srt => name == "r" || crate::CONVERTED_TAGS.contains(&name),
        // whole lines of them: `lossless` tells
        _ => name == "r" || (name != "an" && name != "a" && crate::CONVERTED_TAGS.contains(&name)),
    };
    let mut tags: BTreeSet<String> = BTreeSet::new();
    let (mut braces, mut drawings, mut no_text, mut blank) = (false, false, false, false);
    for e in loaded.doc.events() {
        let text = &e.event.text;
        if text.contains('{') {
            for b in &Line::parse(text).blocks {
                match b {
                    Block::Override { tags: found, .. } => tags.extend(
                        found
                            .iter()
                            .filter(|t| !holds(&t.name))
                            .map(|t| format!("\\{}", t.name)),
                    ),
                    Block::Comment(_) => braces = true,
                    Block::Drawing { .. } => drawings = true,
                    Block::Text(_) => {}
                }
            }
        }
        if text.is_empty() {
            continue;
        }
        if !has_visible_text(text) {
            no_text = true;
        } else if matches!(format, Format::Srt | Format::Vtt) {
            let plain: String = (markup::ass_to_runs(text).0.iter())
                .map(|r| r.text.as_str())
                .collect();
            blank |= plain.split('\n').any(|l| l.trim().is_empty());
        }
    }
    if !tags.is_empty() {
        let tags: Vec<String> = tags.into_iter().collect();
        lost.push(format!("the tags {}", tags.join(", ")));
    }
    for (is, what) in [
        (braces, "the text in braces"),
        (drawings, "the drawings"),
        (no_text, "the lines without text"),
        (blank, "the blank lines inside subtitles"),
    ] {
        if is {
            lost.push(what.to_string());
        }
    }
    if lost.is_empty() && !lossless(&loaded.doc, format, opts) {
        lost.push("some of the formatting".to_string());
    }
    lost
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LoadOptions, load_bytes};

    fn lost(text: &str) -> Vec<String> {
        let l = load_bytes(text.as_bytes(), None, &LoadOptions::default()).unwrap();
        lost_on_save(text.as_bytes(), &l, &SaveOptions::default())
    }

    #[test]
    fn srt() {
        let cue = |body: &str| format!("1\n00:00:01,000 --> 00:00:02,000\n{body}\n\n");
        assert!(lost(&cue("{\\an8}<i>a</i> <font color=\"#ff0000\">b</font>\nc")).is_empty());
        assert_eq!(
            lost(&cue("{\\pos(10,20)\\fad(1,2)}a {note}\n\nb")),
            [
                "the tags \\fad, \\pos",
                "the text in braces",
                "the blank lines inside subtitles"
            ]
        );
        assert_eq!(
            lost("1\n00:00:01,000 --> 00:00:02,000 X1:10 X2:20\n<c.yellow>a</c>\n"),
            ["the positions after the times", "the tags <c>"]
        );
        assert_eq!(lost(&cue("{\\p1}m 0 0{\\p0}")).len(), 3);
    }

    #[test]
    fn vtt() {
        assert!(
            lost("WEBVTT\n\n00:01.000 --> 00:02.000 line:0 align:start\n<i>a</i> &amp; b\n")
                .is_empty()
        );
        assert_eq!(
            lost(concat!(
                "WEBVTT - a title\n\nSTYLE\n::cue { color: red }\n\nNOTE x\n\nNOTE y\n\n",
                "intro\n00:01.000 --> 00:02.000 line:20% position:10%\n",
                "<v Bob>Hi <00:00:01.500>there</v>\n"
            )),
            [
                "the header",
                "the STYLE blocks",
                "the NOTE blocks",
                "the cue names",
                "the cue settings line:20%, position:10%",
                "the tags <v>, <00:00:01.500>"
            ]
        );
    }

    #[test]
    fn frames_and_seconds() {
        assert!(lost("{1}{1}25\n{25}{50}{C:$0000FF}{y:b}a|{y:i}b\n").is_empty());
        assert_eq!(
            lost("{25}{50}{P:1}a {y:i} b\n"),
            ["the codes {P:}", "the text in braces"]
        );
        assert!(lost("[10][20]/a|b\n").is_empty());
    }
}
