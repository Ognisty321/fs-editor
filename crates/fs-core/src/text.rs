//! Line splitting that remembers each line's terminator, so files can be
//! written back byte-for-byte.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum LineEnding {
    CrLf,
    #[default]
    Lf,
    Cr,
    /// Last line of a file without a trailing newline.
    None,
}

impl LineEnding {
    pub const fn as_str(self) -> &'static str {
        match self {
            LineEnding::CrLf => "\r\n",
            LineEnding::Lf => "\n",
            LineEnding::Cr => "\r",
            LineEnding::None => "",
        }
    }

    /// What a new file is written with: LF on every platform, as Aegisub 3.5.1 writes (it wrote
    /// CRLF on Windows before). A file that was read keeps the ending it has.
    pub const fn default_for_new() -> Self {
        LineEnding::Lf
    }

    /// `text`, written with `\n`, in this ending.
    pub fn apply(self, text: String) -> String {
        match self {
            LineEnding::Lf | LineEnding::None => text,
            le => text.replace('\n', le.as_str()),
        }
    }
}

/// A line exactly as it appeared in the source file.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct RawLine {
    pub text: String,
    pub ending: LineEnding,
}

impl RawLine {
    pub fn new(text: impl Into<String>, ending: LineEnding) -> Self {
        RawLine {
            text: text.into(),
            ending,
        }
    }

    pub fn write_to(&self, out: &mut String) {
        out.push_str(&self.text);
        out.push_str(self.ending.as_str());
    }
}

/// Split text into lines, keeping the exact terminator of each.
pub fn split_lines(s: &str) -> Vec<(&str, LineEnding)> {
    let mut out = Vec::new();
    let b = s.as_bytes();
    let mut start = 0;
    // the line ends found a vector register at a time: a typeset line is kilobytes long
    for i in memchr::memchr2_iter(b'\n', b'\r', b) {
        if i < start {
            continue; // the \n of a \r\n already taken
        }
        let (ending, next) = match (b[i], b.get(i + 1)) {
            (b'\n', _) => (LineEnding::Lf, i + 1),
            (_, Some(b'\n')) => (LineEnding::CrLf, i + 2),
            _ => (LineEnding::Cr, i + 1),
        };
        out.push((&s[start..i], ending));
        start = next;
    }
    if start < b.len() {
        out.push((&s[start..], LineEnding::None));
    }
    out
}

/// Most common line ending among the given lines; a new file's where there is none to go by.
pub fn dominant_ending<'a>(endings: impl IntoIterator<Item = &'a LineEnding>) -> LineEnding {
    let (mut crlf, mut lf, mut cr) = (0usize, 0usize, 0usize);
    for e in endings {
        match e {
            LineEnding::CrLf => crlf += 1,
            LineEnding::Lf => lf += 1,
            LineEnding::Cr => cr += 1,
            LineEnding::None => {}
        }
    }
    if crlf + lf + cr == 0 {
        LineEnding::default_for_new()
    } else if lf > crlf && lf >= cr {
        LineEnding::Lf
    } else if cr > crlf && cr > lf {
        LineEnding::Cr
    } else {
        LineEnding::CrLf
    }
}

/// The line ending most of `text`'s lines have.
pub fn ending_of(text: &str) -> LineEnding {
    dominant_ending(split_lines(text).iter().map(|(_, e)| e))
}

#[cfg(test)]
mod tests {
    #[test]
    fn lines_keep_their_endings() {
        use super::LineEnding::{Cr, CrLf, Lf, None};
        let split = super::split_lines;
        assert_eq!(split(""), []);
        assert_eq!(split("a"), [("a", None)]);
        assert_eq!(split("a\n"), [("a", Lf)]);
        assert_eq!(
            split("a\r\nb\rc\n\nd"),
            [("a", CrLf), ("b", Cr), ("c", Lf), ("", Lf), ("d", None)]
        );
        assert_eq!(
            split("\r\r\n\n\r"),
            [("", Cr), ("", CrLf), ("", Lf), ("", Cr)]
        );
        // long lines, as the search goes by more than a byte at a time
        let long = "x".repeat(1000);
        let text = format!("{long}\r\n{long}\n{long}\r{long}");
        assert_eq!(
            split(&text),
            [(&*long, CrLf), (&*long, Lf), (&*long, Cr), (&*long, None)]
        );
    }

    use super::*;

    #[test]
    fn split() {
        let v = split_lines("a\r\nb\nc\rd");
        assert_eq!(
            v,
            vec![
                ("a", LineEnding::CrLf),
                ("b", LineEnding::Lf),
                ("c", LineEnding::Cr),
                ("d", LineEnding::None)
            ]
        );
        assert_eq!(split_lines("a\n"), vec![("a", LineEnding::Lf)]);
        assert_eq!(split_lines(""), vec![]);
        assert_eq!(
            split_lines("\n\n"),
            vec![("", LineEnding::Lf), ("", LineEnding::Lf)]
        );
    }

    #[test]
    fn a_file_keeps_its_ending_and_a_new_one_is_lf() {
        assert_eq!(ending_of("a\r\nb\r\nc\n"), LineEnding::CrLf);
        assert_eq!(ending_of("a\nb\nc\r\n"), LineEnding::Lf);
        assert_eq!(ending_of("a\rb\rc"), LineEnding::Cr);
        assert_eq!(ending_of("one line"), LineEnding::Lf);
        assert_eq!(ending_of(""), LineEnding::Lf);
        assert_eq!(LineEnding::default_for_new(), LineEnding::Lf);
        assert_eq!(LineEnding::CrLf.apply("a\nb\n".into()), "a\r\nb\r\n");
        assert_eq!(LineEnding::Lf.apply("a\nb\n".into()), "a\nb\n");
    }
}
