//! Line-based formats: SRT, MPL2, MicroDVD and TMP.
//!
//! Each parser produces [`Sub`] items whose text is already converted to ASS
//! markup; each writer takes ASS text and converts it back.

use fs_core::Time;
use fs_core::vfr::{Framerate, TimeType};

use crate::markup::{
    Fmt, Run, ass_to_runs, html_to_runs, runs_to_ass, runs_to_html, runs_to_vtt, vtt_unescape,
};

#[derive(Debug, Clone, PartialEq)]
pub struct Sub {
    pub start: Time,
    pub end: Time,
    /// ASS text (override tags, `\N`).
    pub text: String,
}

fn lines_of(text: &str) -> impl Iterator<Item = &str> {
    text.lines().map(|l| l.trim_end_matches('\r'))
}

// ---------------------------------------------------------------------------
// SRT
// ---------------------------------------------------------------------------

/// Parse SubRip. Tolerant of missing indices, extra blank lines, `.` as the
/// millisecond separator, coordinates after the timing and WebVTT headers.
pub fn parse_srt(text: &str) -> Vec<Sub> {
    let mut out = Vec::new();
    let lines: Vec<&str> = lines_of(text).collect();
    let mut i = 0;
    while i < lines.len() {
        let l = lines[i];
        if let Some((a, b)) = l.split_once("-->") {
            let start = Time::parse_srt(a.trim());
            let end = Time::parse_srt(b.split_whitespace().next().unwrap_or(""));
            if let (Some(start), Some(end)) = (start, end) {
                i += 1;
                // the timing or the index and timing of the next cue
                let next_cue = |k: usize| {
                    is_srt_timing(lines[k])
                        || (!lines[k].trim().is_empty()
                            && lines[k].trim().chars().all(|c| c.is_ascii_digit())
                            && lines.get(k + 1).is_some_and(|n| is_srt_timing(n)))
                };
                let mut body: Vec<&str> = Vec::new();
                while i < lines.len() && !next_cue(i) {
                    if lines[i].trim().is_empty() {
                        // blank lines end the cue unless more of its text follows: they are
                        // its line breaks then (Aegisub)
                        match (i..lines.len()).find(|&k| !lines[k].trim().is_empty()) {
                            Some(j) if !next_cue(j) => {
                                body.extend(&lines[i..j]);
                                i = j;
                            }
                            _ => break,
                        }
                    }
                    body.push(lines[i]);
                    i += 1;
                }
                out.push(Sub {
                    start,
                    end,
                    text: runs_to_ass(&html_to_runs(&body.join("\n")), None),
                });
                continue;
            }
        }
        i += 1;
    }
    out
}

fn is_srt_timing(l: &str) -> bool {
    l.split_once("-->").is_some_and(|(a, b)| {
        Time::parse_srt(a.trim()).is_some()
            && Time::parse_srt(b.split_whitespace().next().unwrap_or("")).is_some()
    })
}

/// Whether a timing line has something after its times: SubRip's `X1:… Y2:…`, which is not kept.
pub(crate) fn srt_has_positions(text: &str) -> bool {
    lines_of(text).any(|l| {
        is_srt_timing(l)
            && l.split_once("-->")
                .is_some_and(|(_, b)| b.split_whitespace().nth(1).is_some())
    })
}

/// The writers here end their lines with `\n`; a document's file gets the ending the document
/// has (`save_bytes`).
pub fn write_srt(subs: &[Sub]) -> String {
    use std::fmt::Write;
    let mut s = String::with_capacity(subs.iter().map(|sub| sub.text.len() + 40).sum());
    for (n, sub) in subs.iter().enumerate() {
        let (runs, an) = ass_to_runs(&sub.text);
        let body = runs_to_html(&runs, an);
        let _ = writeln!(s, "{}", n + 1);
        sub.start.write_srt(&mut s);
        s.push_str(" --> ");
        sub.end.write_srt(&mut s);
        s.push('\n');
        // a blank line would end the cue: drop empty lines inside the text
        for l in body.split('\n').filter(|l| !l.trim().is_empty()) {
            s.push_str(l);
            s.push('\n');
        }
        s.push('\n');
    }
    s
}

// ---------------------------------------------------------------------------
// WebVTT: "WEBVTT", then blocks parted by blank lines; a cue is an optional name, its timing
// with settings after it, and its text
// ---------------------------------------------------------------------------

/// Whether the text is WebVTT: it starts with `WEBVTT`, alone on its line or with a space or
/// tab after it.
pub fn is_vtt(text: &str) -> bool {
    text.trim_start_matches('\u{feff}')
        .strip_prefix("WEBVTT")
        .is_some_and(|r| r.is_empty() || r.starts_with([' ', '\t', '\r', '\n']))
}

/// The alignment a cue's settings ask for, as `\an`: `line` gives the row (a percentage, or a
/// line number counted from the top, from the bottom when negative) and `align` the column.
fn vtt_alignment(settings: &str) -> Option<u8> {
    let (mut row, mut col) = (0u8, 2u8); // bottom, centre
    for (key, value) in settings
        .split_whitespace()
        .filter_map(|s| s.split_once(':'))
    {
        let value = value.split(',').next().unwrap_or("");
        match key {
            "line" => {
                row = match value.strip_suffix('%') {
                    Some(p) => match p.parse::<f64>().ok()? {
                        p if p < 100.0 / 3.0 => 6,
                        p if p < 200.0 / 3.0 => 3,
                        _ => 0,
                    },
                    None if value.parse::<f64>().ok()? < 0.0 => 0,
                    None => 6,
                }
            }
            "align" => {
                col = match value {
                    "start" | "left" => 1,
                    "end" | "right" => 3,
                    _ => 2,
                }
            }
            _ => {}
        }
    }
    Some(row + col).filter(|an| *an != 2)
}

/// Parse WebVTT. The header, `NOTE`, `STYLE` and `REGION` blocks hold no line; a cue's name is
/// dropped, its `line` and `align` settings become `\an`, and its tags are read as SRT's are.
pub fn parse_vtt(text: &str) -> Vec<Sub> {
    let mut out = Vec::new();
    let lines: Vec<&str> = lines_of(text.trim_start_matches('\u{feff}')).collect();
    for block in lines.split(|l| l.trim().is_empty()) {
        // the timing is the block's first line, or its second under a name
        let Some(at) = block.iter().take(2).position(|l| l.contains("-->")) else {
            continue;
        };
        let Some((a, b)) = block[at].split_once("-->") else {
            continue;
        };
        let b = b.trim_start();
        let (end, settings) = b.split_once(char::is_whitespace).unwrap_or((b, ""));
        let (Some(start), Some(end)) = (Time::parse_srt(a.trim()), Time::parse_srt(end)) else {
            continue;
        };
        let mut runs = html_to_runs(&block[at + 1..].join("\n"));
        for r in &mut runs {
            r.text = vtt_unescape(&r.text);
        }
        out.push(Sub {
            start,
            end,
            text: runs_to_ass(&runs, vtt_alignment(settings)),
        });
    }
    out
}

/// The parts of a WebVTT file [`parse_vtt`] reads no line from and [`write_vtt`] does not write,
/// named for a message.
pub(crate) fn vtt_extras(text: &str) -> Vec<String> {
    let lines: Vec<&str> = lines_of(text.trim_start_matches('\u{feff}')).collect();
    let mut lost: Vec<String> = Vec::new();
    let mut settings: Vec<&str> = Vec::new();
    let mut add = |what: String| {
        if !lost.contains(&what) {
            lost.push(what);
        }
    };
    for (n, block) in lines.split(|l| l.trim().is_empty()).enumerate() {
        let Some(first) = block.first() else { continue };
        // cues may follow the first line at once
        let block = if n == 0 && is_vtt(first) {
            if first.trim() != "WEBVTT" || block.get(1).is_some_and(|l| !l.contains("-->")) {
                add("the header".into());
            }
            &block[1..]
        } else {
            block
        };
        let Some(at) = block.iter().take(2).position(|l| l.contains("-->")) else {
            if n > 0 {
                add(match block[0].split_whitespace().next() {
                    Some(k @ ("NOTE" | "STYLE" | "REGION")) => format!("the {k} blocks"),
                    _ => "the text outside the cues".into(),
                });
            }
            continue;
        };
        if at > 0 {
            add("the cue names".into());
        }
        // after the end time; what `write_vtt` writes, or what means the same, is kept
        let after = block[at].split_once("-->").map_or("", |(_, b)| b);
        for s in after.split_whitespace().skip(1) {
            let kept = match s.split_once(':') {
                Some(("line", v)) => matches!(v, "0" | "50%" | "-1" | "100%"),
                Some(("align", _)) => true,
                _ => false,
            };
            if !kept && !settings.contains(&s) {
                settings.push(s);
            }
        }
    }
    if !settings.is_empty() {
        // a file may place every cue by itself
        let more = if settings.len() > 4 { ", …" } else { "" };
        settings.truncate(4);
        lost.push(format!("the cue settings {}{more}", settings.join(", ")));
    }
    lost
}

/// Write WebVTT: italics, bold and underline are its tags, the rest of the formatting it has no
/// tag for, and an alignment other than bottom centre is told by the cue's settings.
pub fn write_vtt(subs: &[Sub]) -> String {
    use std::fmt::Write;
    let mut s =
        String::with_capacity(subs.iter().map(|sub| sub.text.len() + 40).sum::<usize>() + 8);
    s.push_str("WEBVTT\n");
    let clock = |s: &mut String, t: Time| {
        let t = t.0.max(0);
        let _ = write!(
            s,
            "{:02}:{:02}:{:02}.{:03}",
            t / 3_600_000,
            (t / 60_000) % 60,
            (t / 1000) % 60,
            t % 1000
        );
    };
    for sub in subs {
        let (runs, an) = ass_to_runs(&sub.text);
        s.push('\n');
        clock(&mut s, sub.start);
        s.push_str(" --> ");
        clock(&mut s, sub.end);
        let an = an.filter(|a| (1..=9).contains(a)).unwrap_or(2);
        match (an - 1) / 3 {
            1 => s.push_str(" line:50%"),
            2 => s.push_str(" line:0"),
            _ => {}
        }
        match an % 3 {
            1 => s.push_str(" align:left"),
            0 => s.push_str(" align:right"),
            _ => {}
        }
        s.push('\n');
        // a blank line would end the cue: drop empty lines inside the text
        for l in runs_to_vtt(&runs)
            .split('\n')
            .filter(|l| !l.trim().is_empty())
        {
            s.push_str(l);
            s.push('\n');
        }
    }
    s
}

// ---------------------------------------------------------------------------
// MPL2: [start][end]text, deciseconds, '|' newline, leading '/' italics
// ---------------------------------------------------------------------------

pub fn parse_mpl2(text: &str) -> Vec<Sub> {
    let mut out: Vec<Sub> = Vec::new();
    for l in lines_of(text) {
        let Some((start, rest)) = bracket_num(l, '[', ']') else {
            continue;
        };
        let (end, body) = match bracket_num(rest, '[', ']') {
            Some((e, b)) => (Some(e), b),
            None => match rest.strip_prefix("[]") {
                Some(b) => (None, b),
                None => continue,
            },
        };
        let start = Time(start.saturating_mul(100));
        let end = (end.map(|e| Time(e.saturating_mul(100)))).unwrap_or(start + Time(3000));
        out.push(Sub {
            start,
            end,
            text: slash_lines_to_ass(body),
        });
    }
    out
}

pub fn write_mpl2(subs: &[Sub]) -> String {
    let mut s = String::new();
    for sub in subs {
        s.push_str(&format!(
            "[{}][{}]{}\n",
            (sub.start.ms() + 50) / 100,
            (sub.end.ms() + 50) / 100,
            ass_to_slash_lines(&sub.text)
        ));
    }
    s
}

/// `/` (MPL2, TMP) italics per `|`-separated line.
fn slash_lines_to_ass(body: &str) -> String {
    let mut runs = Vec::new();
    for (k, part) in body.split('|').enumerate() {
        let (i, t) = match part.strip_prefix('/') {
            Some(t) => (true, t),
            None => (false, part),
        };
        let text = if k > 0 {
            format!("\n{t}")
        } else {
            t.to_string()
        };
        runs.push(Run {
            fmt: Fmt {
                i,
                ..Default::default()
            },
            text,
        });
    }
    // a line break belongs to the previous formatting so tags are minimal
    for k in 1..runs.len() {
        if runs[k].text.starts_with('\n') && runs[k].fmt != runs[k - 1].fmt {
            runs[k].text.remove(0);
            runs[k - 1].text.push('\n');
        }
    }
    runs_to_ass(&runs, None)
}

fn ass_to_slash_lines(text: &str) -> String {
    let (runs, _) = ass_to_runs(text);
    // per output line: italic if every non-empty run on it is italic
    let mut lines: Vec<(String, bool, bool)> = vec![(String::new(), true, false)];
    for r in &runs {
        for (k, piece) in r.text.split('\n').enumerate() {
            if k > 0 {
                lines.push((String::new(), true, false));
            }
            let cur = lines.last_mut().unwrap();
            cur.0.push_str(piece);
            if !piece.trim().is_empty() {
                cur.1 &= r.fmt.i;
                cur.2 = true;
            }
        }
    }
    lines
        .into_iter()
        .map(|(t, it, any)| if it && any { format!("/{t}") } else { t })
        .collect::<Vec<_>>()
        .join("|")
}

fn bracket_num(s: &str, open: char, close: char) -> Option<(i64, &str)> {
    let r = s.trim_start().strip_prefix(open)?;
    let e = r.find(close)?;
    let n: i64 = r[..e].trim().parse().ok()?;
    Some((n, &r[e + close.len_utf8()..]))
}

// ---------------------------------------------------------------------------
// MicroDVD: {start}{end}text in frames
// ---------------------------------------------------------------------------

/// Parse MicroDVD. If the first line is `{1}{1}<fps>` that frame rate is
/// used (and returned); otherwise `default_fps`.
pub fn parse_microdvd(text: &str, default_fps: &Framerate) -> (Vec<Sub>, Option<f64>) {
    let mut out = Vec::new();
    let mut fps_decl = None;
    let mut fr = default_fps.clone();
    for (n, l) in lines_of(text).enumerate() {
        let l = if n == 0 {
            l.trim_start_matches('\u{feff}')
        } else {
            l
        };
        let Some((sf, rest)) = bracket_num(l, '{', '}') else {
            continue;
        };
        let (ef, body) = match bracket_num(rest, '{', '}') {
            Some((e, b)) => (Some(e), b),
            None => match rest.strip_prefix("{}") {
                Some(b) => (None, b),
                None => continue,
            },
        };
        if out.is_empty()
            && fps_decl.is_none()
            && sf <= 1
            && ef.is_some_and(|e| e <= 1)
            && let Ok(v) = body.trim().replace(',', ".").parse::<f64>()
            && v > 0.0
            && let Ok(f) = Framerate::from_fps(v)
        {
            fps_decl = Some(v);
            fr = f;
            continue;
        }
        let start = Time(fr.time_at_frame(sf, TimeType::Start).max(0));
        let end = match ef {
            Some(e) => Time(fr.time_at_frame(e, TimeType::End).max(0)),
            None => start + Time(3000),
        };
        out.push(Sub {
            start,
            end,
            text: microdvd_to_ass(body),
        });
    }
    (out, fps_decl)
}

/// The control codes [`microdvd_to_ass`] takes off a line without reading them, for a message.
pub(crate) fn microdvd_dropped_codes(text: &str) -> Vec<String> {
    let found: Vec<String> = ["{P:", "{p:", "{O:", "{o:", "{H:", "{h:"]
        .into_iter()
        .filter(|code| text.contains(code))
        .map(|code| format!("{code}}}"))
        .collect();
    if found.is_empty() {
        return found;
    }
    vec![format!("the codes {}", found.join(", "))]
}

fn microdvd_to_ass(body: &str) -> String {
    let mut runs: Vec<Run> = Vec::new();
    let mut global = Fmt::default();
    for (k, part) in body.split('|').enumerate() {
        let mut fmt = global.clone();
        let mut rest = part;
        // leading control codes: {y:i}, {Y:b}, {c:$BBGGRR}, {f:..}, {s:..}
        while let Some(r) = rest.strip_prefix('{') {
            let Some(e) = r.find('}') else { break };
            let code = &r[..e];
            let Some((key, val)) = code.split_once(':') else {
                break;
            };
            let upper = key.chars().next().is_some_and(|c| c.is_ascii_uppercase());
            let target = if upper { &mut global } else { &mut fmt };
            match key.to_ascii_lowercase().as_str() {
                "y" => {
                    for c in val.chars() {
                        match c.to_ascii_lowercase() {
                            'i' => target.i = true,
                            'b' => target.b = true,
                            'u' => target.u = true,
                            's' => target.s = true,
                            _ => {}
                        }
                    }
                }
                "c" => {
                    let hex = val.trim().trim_start_matches('$');
                    if let Ok(v) = u32::from_str_radix(hex, 16) {
                        target.color = Some(fs_core::Color::rgb(
                            v as u8,
                            (v >> 8) as u8,
                            (v >> 16) as u8,
                        ));
                    }
                }
                "f" => target.face = Some(val.trim().to_string()).filter(|f| !f.is_empty()),
                "s" => target.size = val.trim().parse().ok().filter(|s: &f64| *s > 0.0),
                "p" | "o" | "h" => {}
                _ => break,
            }
            if upper {
                fmt = merge(&global, &fmt);
            }
            rest = &r[e + 1..];
        }
        // '/' at the start of a line is italics in many MicroDVD files too
        if let Some(r) = rest.strip_prefix('/') {
            fmt.i = true;
            rest = r;
        }
        let text = if k > 0 {
            format!("\n{rest}")
        } else {
            rest.to_string()
        };
        runs.push(Run { fmt, text });
    }
    for k in 1..runs.len() {
        if runs[k].text.starts_with('\n') && runs[k].fmt != runs[k - 1].fmt {
            runs[k].text.remove(0);
            runs[k - 1].text.push('\n');
        }
    }
    runs_to_ass(&runs, None)
}

fn merge(g: &Fmt, l: &Fmt) -> Fmt {
    Fmt {
        i: g.i || l.i,
        b: g.b || l.b,
        u: g.u || l.u,
        s: g.s || l.s,
        color: l.color.or(g.color),
        face: l.face.clone().or_else(|| g.face.clone()),
        size: l.size.or(g.size),
    }
}

/// ASS text as MicroDVD's: every `|`-separated line under the control codes of its own that
/// `microdvd_to_ass` reads. They cover whole lines, so what only a part of one has is left out.
fn ass_to_microdvd(text: &str) -> String {
    let (runs, _) = ass_to_runs(text);
    // the text of each line, and what all of it shares
    let mut lines: Vec<(String, Option<Fmt>)> = vec![Default::default()];
    for r in &runs {
        for (k, piece) in r.text.split('\n').enumerate() {
            if k > 0 {
                lines.push(Default::default());
            }
            let Some((line, shared)) = lines.last_mut() else {
                continue;
            };
            line.push_str(piece);
            if !piece.trim().is_empty() {
                *shared = Some(match shared.take() {
                    None => r.fmt.clone(),
                    Some(f) => Fmt {
                        i: f.i && r.fmt.i,
                        b: f.b && r.fmt.b,
                        u: f.u && r.fmt.u,
                        s: f.s && r.fmt.s,
                        color: f.color.filter(|c| r.fmt.color == Some(*c)),
                        size: f.size.filter(|s| r.fmt.size == Some(*s)),
                        face: f.face.filter(|n| r.fmt.face.as_ref() == Some(n)),
                    },
                });
            }
        }
    }
    let mut out = String::with_capacity(text.len());
    for (k, (line, fmt)) in lines.into_iter().enumerate() {
        if k > 0 {
            out.push('|');
        }
        let fmt = fmt.unwrap_or_default();
        let styles: Vec<&str> = [(fmt.i, "i"), (fmt.b, "b"), (fmt.u, "u"), (fmt.s, "s")]
            .into_iter()
            .filter_map(|(on, code)| on.then_some(code))
            .collect();
        if !styles.is_empty() {
            out.push_str(&format!("{{y:{}}}", styles.join(",")));
        }
        if let Some(c) = fmt.color {
            out.push_str(&format!("{{c:${:02X}{:02X}{:02X}}}", c.b, c.g, c.r));
        }
        // a `|` in the name would end the line
        if let Some(f) = fmt.face.filter(|f| !f.contains('|')) {
            out.push_str(&format!("{{f:{f}}}"));
        }
        if let Some(s) = fmt.size {
            out.push_str(&format!("{{s:{}}}", fs_core::model::fmt_f64(s)));
        }
        out.push_str(&line);
    }
    out
}

/// The `{1}{1}fps` line is Aegisub's: for a constant rate only, to six places.
pub fn write_microdvd(subs: &[Sub], fr: &Framerate, declare_fps: bool) -> String {
    let mut s = String::new();
    if declare_fps && !fr.is_vfr() {
        let fps = format!("{:.6}", fr.fps());
        let fps = fps.trim_end_matches('0').trim_end_matches('.');
        s.push_str(&format!("{{1}}{{1}}{fps}\n"));
    }
    for sub in subs {
        let sf = fr.frame_at_time(sub.start.ms(), TimeType::Start);
        let ef = fr.frame_at_time(sub.end.ms(), TimeType::End);
        let body = ass_to_microdvd(&sub.text);
        s.push_str(&format!("{{{sf}}}{{{ef}}}{body}\n"));
    }
    s
}

// ---------------------------------------------------------------------------
// TMP: H:MM:SS:text (no end times)
// ---------------------------------------------------------------------------

/// The start and text of a TMPlayer line: `H:MM:SS:text`, `=` and TMP+'s `,1=` before the
/// text, and Kainote's `;`, `,` and space.
pub(crate) fn tmp_line(l: &str) -> Option<(Time, &str)> {
    fn num(s: &str) -> Option<(i64, &str)> {
        let n = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
        Some((s[..n].parse().ok()?, &s[n..]))
    }
    let (h, r) = num(l.trim_start_matches('\u{feff}'))?;
    let (m, r) = num(r.strip_prefix([':', ';'])?)?;
    let (s, r) = num(r.strip_prefix([':', ';'])?)?;
    let r = match r.strip_prefix(',').and_then(num) {
        Some((_, after)) if after.starts_with(['=', ':']) => after,
        _ => r,
    };
    let text = r.strip_prefix([':', ';', '=', ',', ' '])?;
    Some((Time::from_hmsms(h, m, s, 0), text))
}

/// Parse TMPlayer. End time = next line's start, capped at `max_duration`.
pub fn parse_tmp(text: &str, max_duration: Time) -> Vec<Sub> {
    let starts: Vec<(Time, String)> = lines_of(text)
        .filter_map(tmp_line)
        .map(|(t, body)| (t, slash_lines_to_ass(body)))
        .collect();
    let mut out = Vec::new();
    for k in 0..starts.len() {
        let (s, ref text) = starts[k];
        if text.trim().is_empty() {
            continue;
        }
        let next = starts.get(k + 1).map(|n| n.0).unwrap_or(s + max_duration);
        let end = next.min(s + max_duration).max(s);
        out.push(Sub {
            start: s,
            end,
            text: text.clone(),
        });
    }
    out
}

pub fn write_tmp(subs: &[Sub]) -> String {
    let mut s = String::new();
    for (k, sub) in subs.iter().enumerate() {
        let t = sub.start.ms() / 1000;
        s.push_str(&format!(
            "{}:{:02}:{:02}:{}\n",
            t / 3600,
            (t / 60) % 60,
            t % 60,
            ass_to_slash_lines(&sub.text)
        ));
        // TMP has no end times: emit an empty line when there is a gap
        let gap_end = subs.get(k + 1).map(|n| n.start).unwrap_or(Time(i64::MAX));
        if sub.end < gap_end
            && subs
                .get(k + 1)
                .is_some_and(|n| n.start.ms() / 1000 > sub.end.ms() / 1000)
        {
            let e = sub.end.ms() / 1000;
            s.push_str(&format!(
                "{}:{:02}:{:02}:\n",
                e / 3600,
                (e / 60) % 60,
                e % 60
            ));
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vtt_reads_cues_only() {
        let text = concat!(
            "\u{feff}WEBVTT - a title\nKind: captions\n\nNOTE\nnot a cue --> at all\n\n",
            "STYLE\n::cue { color: red }\n\n",
            "intro\n00:01.000 --> 00:02.500 line:0 align:left\n<v Bob>Hi &amp; <i>bye</i>\nsecond line\n\n",
            "01:00:00.000 --> 01:00:01.000\n<c.yellow>x</c> &lt;3\n\n",
            "00:00:05.000 --> 00:00:06.000 line:50% align:end\nmid\n"
        );
        assert!(is_vtt(text));
        assert!(!is_vtt("WEBVTTX\n"));
        let subs = parse_vtt(text);
        assert_eq!(subs.len(), 3);
        assert_eq!((subs[0].start, subs[0].end), (Time(1000), Time(2500)));
        assert_eq!(subs[0].text, r"{\an7}Hi & {\i1}bye{\i0}\Nsecond line");
        assert_eq!(
            (subs[1].start, subs[1].text.as_str()),
            (Time(3_600_000), "x <3")
        );
        assert_eq!(subs[2].text, r"{\an6}mid");
    }

    #[test]
    fn vtt_roundtrip() {
        let sub = |start: i64, end: i64, text: &str| Sub {
            start: Time(start),
            end: Time(end),
            text: text.into(),
        };
        let subs = vec![
            sub(1000, 2500, r"{\an8}Top {\i1}it{\i0} & <b>\Nnext"),
            sub(3_723_004, 3_724_000, "plain"),
            sub(5000, 6000, r"{\an1}left"),
        ];
        let text = write_vtt(&subs);
        assert_eq!(
            text,
            concat!(
                "WEBVTT\n\n00:00:01.000 --> 00:00:02.500 line:0\nTop <i>it</i> &amp; &lt;b&gt;\nnext\n\n",
                "01:02:03.004 --> 01:02:04.000\nplain\n\n00:00:05.000 --> 00:00:06.000 align:left\nleft\n"
            )
        );
        assert_eq!(parse_vtt(&text), subs);
    }

    #[test]
    fn srt() {
        let src = "1\r\n00:00:01,000 --> 00:00:02,500\r\n<i>Hello</i>\r\nworld\r\n\r\n2\r\n00:00:03,000 --> 00:00:04,000 X1:10 X2:20\r\n{\\an8}Top\r\n\r\n";
        let subs = parse_srt(src);
        assert_eq!(subs.len(), 2);
        assert_eq!(subs[0].start, Time(1000));
        assert_eq!(subs[0].end, Time(2500));
        assert_eq!(subs[0].text, r"{\i1}Hello{\i0}\Nworld");
        assert_eq!(subs[1].text, r"{\an8}Top");
        let out = write_srt(&subs);
        assert_eq!(
            out,
            "1\n00:00:01,000 --> 00:00:02,500\n<i>Hello</i>\nworld\n\n2\n00:00:03,000 --> 00:00:04,000\n{\\an8}Top\n\n"
        );
        assert_eq!(parse_srt(&out), subs);
    }

    #[test]
    fn srt_without_indices_and_blank_lines() {
        let subs =
            parse_srt("00:00:01.000 --> 00:00:02.000\nA\n00:00:03,000 --> 00:00:04,000\nB\n");
        assert_eq!(subs.len(), 2);
        assert_eq!(subs[1].text, "B");
        // a blank line inside a cue keeps the text after it (Aegisub); one before the next
        // cue's index or timing ends it
        let subs = parse_srt(
            "1\n00:00:01,000 --> 00:00:02,000\nA\n\n\nmore\n\n2\n00:00:03,000 --> 00:00:04,000\n\nB\n\n12\n\n",
        );
        assert_eq!(subs.len(), 2);
        assert_eq!(subs[0].text, r"A\N\N\Nmore");
        assert_eq!(subs[1].text, r"\NB\N\N12");
    }

    #[test]
    fn mpl2() {
        let subs = parse_mpl2("[10][25]/Kursywa|zwykły\n[30][]bez końca\n");
        assert_eq!(subs[0].start, Time(1000));
        assert_eq!(subs[0].end, Time(2500));
        assert_eq!(subs[0].text, r"{\i1}Kursywa\N{\i0}zwykły");
        assert_eq!(subs[1].end, Time(6000));
        assert_eq!(write_mpl2(&subs[..1]), "[10][25]/Kursywa|zwykły\n");
    }

    #[test]
    fn microdvd() {
        let fr = Framerate::from_fps(25.0).unwrap();
        let (subs, fps) = parse_microdvd(
            "{1}{1}25\n{25}{50}{y:i}Hej|ty\n{75}{100}{Y:b}A|B\n",
            &Framerate::default(),
        );
        assert_eq!(fps, Some(25.0));
        assert_eq!(subs.len(), 2);
        assert_eq!(subs[0].text, r"{\i1}Hej\N{\i0}ty");
        assert_eq!(subs[1].text, r"{\b1}A\NB");
        let fs = fr.frame_at_time(subs[0].start.ms(), TimeType::Start);
        assert_eq!(fs, 25);
        let out = write_microdvd(&subs[..1], &fr, true);
        assert_eq!(out, "{1}{1}25\n{25}{50}{y:i}Hej|ty\n");
        let ntsc = Framerate::from_rational(24000, 1001, false).unwrap();
        assert!(write_microdvd(&[], &ntsc, true).starts_with("{1}{1}23.976024\n"));
        // a variable rate has none to name
        let vfr = Framerate::from_timecodes(vec![0, 40, 80, 100]).unwrap();
        assert_eq!(
            write_microdvd(&subs[..1], &vfr, true),
            "{30}{60}{y:i}Hej|ty\n"
        );
    }

    /// Every code the reader understands is written back, on the lines it covers.
    #[test]
    fn microdvd_control_codes() {
        let fr = Framerate::from_fps(25.0).unwrap();
        let written = |body: &str| {
            let (subs, _) = parse_microdvd(&format!("{{25}}{{50}}{body}\n"), &fr);
            let out = write_microdvd(&subs, &fr, false);
            // and reads back the same
            assert_eq!(parse_microdvd(&out, &fr).0, subs, "{body}");
            out["{25}{50}".len()..].trim_end().to_string()
        };
        for body in [
            "{y:b}{c:$0000FF}red bold|{c:$0000FF}{f:Arial}{s:20}it",
            "{y:i,b,u,s}all|none",
            "{y:i}a||{y:i}b",
        ] {
            assert_eq!(written(body), body);
        }
        assert_eq!(
            written("{C:$0000FF}{y:b}red bold|{y:i}it"),
            "{y:b}{c:$0000FF}red bold|{y:i}{c:$0000FF}it"
        );
        // a part of a line cannot have its own
        let part = Sub {
            start: Time(1000),
            end: Time(2000),
            text: r"{\b1}a {\c&H0000FF&}b".into(),
        };
        assert!(write_microdvd(&[part], &fr, false).ends_with("}{y:b}a b\n"));
    }

    #[test]
    fn tmp_variants() {
        let starts = |t: &str| {
            parse_tmp(t, Time(5000))
                .iter()
                .map(|s| (s.start.ms(), s.text.clone()))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            starts(
                "0:00:01=a\n00;00;02;b\n0:00:03 c\n0:00:04,1=d\n0:00:05,e\n0:00:06\nx:00:07:f\n"
            ),
            [
                (1000, "a".into()),
                (2000, "b".into()),
                (3000, "c".into()),
                (4000, "d".into()),
                (5000, "e".into())
            ]
        );
    }

    #[test]
    fn tmp() {
        let subs = parse_tmp(
            "0:00:01:Pierwsza|linia\n0:00:03:Druga\n0:00:30:\n",
            Time(5000),
        );
        assert_eq!(subs.len(), 2);
        assert_eq!(subs[0].end, Time(3000));
        assert_eq!(subs[1].end, Time(8000));
        assert_eq!(subs[0].text, r"Pierwsza\Nlinia");
        assert_eq!(write_tmp(&subs), "0:00:01:Pierwsza|linia\n0:00:03:Druga\n");
    }
}
