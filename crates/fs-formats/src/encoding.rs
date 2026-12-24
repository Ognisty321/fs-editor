//! Text encoding detection and conversion.
//!
//! Detection order: byte-order mark → strict UTF-8 → statistical guess
//! (`chardetng`, with a Polish/Central-European bias since that's where most
//! legacy-encoded subtitles that reach this editor come from).

use std::borrow::Cow;

use encoding_rs::{Encoding, ISO_8859_2, UTF_8, UTF_16BE, UTF_16LE, WINDOWS_1250, WINDOWS_1252};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Decoded {
    pub encoding: &'static Encoding,
    pub bom: bool,
}

/// Detect the encoding of `bytes` without decoding.
pub fn detect(bytes: &[u8]) -> Decoded {
    detect_text(bytes).0
}

/// [`detect`], and the text itself when the bytes are UTF-8 from end to end with no BOM:
/// finding that out is reading all of them, which a script of a hundred megabytes is not put
/// through twice.
fn detect_text(bytes: &[u8]) -> (Decoded, Option<&str>) {
    let found = |encoding| Decoded {
        encoding,
        bom: false,
    };
    if let Some((enc, _)) = Encoding::for_bom(bytes) {
        let with_bom = Decoded {
            encoding: enc,
            bom: true,
        };
        return (with_bom, None);
    }
    // UTF-16 without BOM: lots of zero bytes in alternating positions.
    if bytes.len() >= 4 {
        let n = bytes.len().min(4096) & !1;
        let (mut even0, mut odd0) = (0usize, 0usize);
        for (i, b) in bytes[..n].iter().enumerate() {
            if *b == 0 {
                if i % 2 == 0 { even0 += 1 } else { odd0 += 1 }
            }
        }
        if odd0 > n / 8 && even0 * 8 <= odd0 / 8 {
            return (found(UTF_16LE), None);
        }
        if even0 > n / 8 && odd0 * 8 <= even0 / 8 {
            return (found(UTF_16BE), None);
        }
    }
    match std::str::from_utf8(bytes) {
        Ok(text) => return (found(UTF_8), Some(text)),
        // UTF-8 that is only invalid because the final multi-byte sequence was cut. When that is
        // all that is not ASCII, and starts with a Polish letter of the code pages, it is the end
        // of `być` or `mogę…`
        Err(e)
            if e.error_len().is_none()
                && !(bytes[..e.valid_up_to()].is_ascii()
                    && matches!(
                        bytes[e.valid_up_to()..],
                        // Ć Ę Ń Ó ć ę ń ó
                        [0xC6 | 0xCA | 0xD1 | 0xD3 | 0xE6 | 0xEA | 0xF1 | 0xF3, ..]
                    )) =>
        {
            return (found(UTF_8), None);
        }
        Err(_) => {}
    }
    let mut det = chardetng::EncodingDetector::new(chardetng::Iso2022JpDetection::Deny);
    det.feed(bytes, true);
    let guess = |tld| det.guess(tld, chardetng::Utf8Detection::Deny);
    let mut encoding = guess(Some(b"pl"));
    if encoding == ISO_8859_2 && is_cp1250_not_iso(bytes) {
        encoding = WINDOWS_1250;
    }
    // the hint takes Western European text for Central European too
    if [ISO_8859_2, WINDOWS_1250].contains(&encoding)
        && guess(None) == WINDOWS_1252
        && is_western(bytes)
    {
        encoding = WINDOWS_1252;
    }
    (found(encoding), None)
}

fn count_of(bytes: &[u8], set: &[u8]) -> usize {
    bytes.iter().filter(|b| set.contains(b)).count()
}

/// Whether text taken for ISO-8859-2 is Windows-1250. In Polish the two differ in Ą Ś Ź ą ś ź
/// alone, and a text with no ś, ź or typographic quotes leaves the ą to tell them apart by,
/// which is ISO's š.
fn is_cp1250_not_iso(bytes: &[u8]) -> bool {
    // letters and quotes of Windows-1250, control characters in ISO-8859-2
    if bytes.iter().any(|b| (0x80..=0x9F).contains(b)) {
        return true;
    }
    // ISO's Ą Ś Ź ą ś ź
    if count_of(bytes, b"\xA1\xA6\xAC\xB1\xB6\xBC") > 0 {
        return false;
    }
    // Czech and Slovak have the š: their letters (ISO's Š Ť Ž ľ ť ž, and Á Č Í Ď Ř Ů Ý á č ě í ď
    // ř ů ý of both) against the ones only Polish has (Ł Ż ł ż Ć Ę Ń ć ę ń)
    let czech = count_of(
        bytes,
        b"\xA9\xAB\xAE\xB5\xBB\xBE\xC1\xC8\xCD\xCF\xD8\xD9\xDD\xE1\xE8\xEC\xED\xEF\xF8\xF9\xFD",
    );
    let polish = count_of(bytes, b"\xA3\xAF\xB3\xBF\xC6\xCA\xD1\xE6\xEA\xF1");
    czech == 0 || czech < polish
}

/// Whether text that Windows-1252 suits has more of that encoding's letters than of the ones
/// Polish has in Windows-1250 in the same places.
fn is_western(bytes: &[u8]) -> bool {
    // Ą Ę Ł Ś Ź Ż Ć ą ę ł ś ź ż ć; ó and ń are ó and ñ
    const POLISH: &[u8] = b"\xA5\xCA\xA3\x8C\x8F\xAF\xC6\xB9\xEA\xB3\x9C\x9F\xBF\xE6";
    let mut polish = count_of(bytes, POLISH);
    let mut western = bytes
        .iter()
        .filter(|&&b| {
            b >= 0xC0 && !POLISH.contains(&b) && !b"\xD1\xD3\xD7\xF1\xF3\xF7".contains(&b)
        })
        .count();
    // a ż before a capital is Spanish: ¿Qué
    let questions = bytes
        .windows(2)
        .filter(|w| w[0] == 0xBF && matches!(w[1], b'A'..=b'Z' | 0xC0..=0xDE))
        .count();
    polish -= questions;
    western += questions;
    // Õ Û õ û are Hungarian Ő Ű ő ű, unless À Ã Ç È Ê à ã ç è ê ù are about, which it has not
    let hungarian = count_of(bytes, b"\xD5\xDB\xF5\xFB");
    let romance = count_of(bytes, b"\xC0\xC3\xC7\xC8\xCA\xE0\xE3\xE7\xE8\xEA\xF9");
    western > polish && (hungarian == 0 || hungarian < romance)
}

/// Decode bytes; returns text (BOM removed) and what was detected. When
/// `forced` is given that encoding is used regardless of detection. The text of valid UTF-8
/// is the bytes themselves, not a copy of them.
pub fn decode<'a>(bytes: &'a [u8], forced: Option<&'static Encoding>) -> (Cow<'a, str>, Decoded) {
    let (det, utf8) = detect_text(bytes);
    let det = match forced {
        Some(f) => Decoded {
            encoding: f,
            bom: det.bom && det.encoding == f,
        },
        None => det,
    };
    if let Some(text) = utf8.filter(|_| det.encoding == UTF_8) {
        return (Cow::Borrowed(text), det);
    }
    let body = if det.bom {
        let (_, bom_len) = Encoding::for_bom(bytes).unwrap_or((det.encoding, 0));
        &bytes[bom_len..]
    } else {
        bytes
    };
    let (text, _) = det.encoding.decode_without_bom_handling(body);
    (text, det)
}

/// Whether `encoding` has every character of `text` (else `encode` writes `&#NNNN;`).
pub fn holds(text: &str, encoding: &'static Encoding) -> bool {
    [UTF_8, UTF_16LE, UTF_16BE].contains(&encoding) || !encoding.encode(text).2
}

/// Encode text; writes a BOM for UTF-8 when `bom` is set, and always for UTF-16: few players
/// read UTF-16 without one.
pub fn encode(text: &str, encoding: &'static Encoding, bom: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() + 3);
    if encoding == UTF_16LE {
        out.extend_from_slice(&[0xFF, 0xFE]);
        for u in text.encode_utf16() {
            out.extend_from_slice(&u.to_le_bytes());
        }
        return out;
    }
    if encoding == UTF_16BE {
        out.extend_from_slice(&[0xFE, 0xFF]);
        for u in text.encode_utf16() {
            out.extend_from_slice(&u.to_be_bytes());
        }
        return out;
    }
    if encoding == UTF_8 && bom {
        out.extend_from_slice(b"\xEF\xBB\xBF");
    }
    let (bytes, _, _) = encoding.encode(text);
    out.extend_from_slice(&bytes);
    out
}

/// Look up an encoding by WHATWG label (`utf-8`, `windows-1250`, `cp1250`, …).
pub fn by_name(name: &str) -> Option<&'static Encoding> {
    let n = name.trim().to_ascii_lowercase();
    let n = match n.as_str() {
        "cp1250" => "windows-1250",
        "cp1251" => "windows-1251",
        "cp1252" => "windows-1252",
        "utf8" => "utf-8",
        "utf16" | "utf-16" => "utf-16le",
        other => other,
    };
    Encoding::for_label(n.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_roundtrip() {
        let s = "Zażółć gęślą jaźń";
        for enc in [UTF_16LE, UTF_16BE, UTF_8] {
            for bom in [true, false] {
                let b = encode(s, enc, bom);
                let (t, d) = decode(&b, None);
                assert_eq!(t, s, "{} bom={bom}", enc.name());
                assert_eq!(d.encoding, enc);
                // UTF-16 always has one
                assert_eq!(d.bom, bom || enc != UTF_8);
            }
        }
    }

    /// Valid UTF-8 is not copied, with a BOM or without; a forced encoding still decodes it its
    /// own way, and a cut last character is replaced as before.
    #[test]
    fn utf8_is_borrowed() {
        let s = "Zażółć gęślą jaźń";
        for bom in [false, true] {
            let b = encode(s, UTF_8, bom);
            for forced in [None, Some(UTF_8)] {
                let (t, d) = decode(&b, forced);
                assert!(matches!(t, Cow::Borrowed(_)), "bom={bom}");
                assert_eq!((&*t, d.encoding, d.bom), (s, UTF_8, bom));
            }
        }
        let b = encode(s, UTF_8, false);
        let (t, d) = decode(&b, Some(encoding_rs::WINDOWS_1250));
        assert_eq!(d.encoding, encoding_rs::WINDOWS_1250);
        assert_ne!(t, s);
        let (t, d) = decode(&b[..b.len() - 1], None);
        assert_eq!((&*t, d.encoding), ("Zażółć gęślą jaź\u{fffd}", UTF_8));
    }

    /// What `text` in `enc` is read as.
    fn read_back(text: &str, enc: &'static Encoding) -> String {
        let (bytes, _, lacking) = enc.encode(text);
        assert!(!lacking, "{text}");
        decode(&bytes, None).0.into_owned()
    }

    /// An ą with no ś, ź or quotes beside it is not ISO-8859-2's š; the Czech and Slovak š stays.
    #[test]
    fn cp1250_or_iso() {
        for text in [
            "1\n00:00:01,000 --> 00:00:02,000\nSą tu.\n",
            "Mąż wrócił?",
            "Dokąd idą? Tam, gdzie się kąpią.",
            "Mąż André już tu są ©",
            "Wróć",
            "To nie może być",
            "Nie mogę…",
            "Zażółć gęślą jaźń",
        ] {
            assert_eq!(read_back(text, WINDOWS_1250), text);
        }
        for text in ["Są tam ślady", "Weź tę gałąź", "ŁÓDŹ I MĄŻ", "Wróć"] {
            assert_eq!(read_back(text, ISO_8859_2), text);
        }
        for text in [
            "Příliš žluťoučký kůň úpěl ďábelské ódy.",
            "Děkuji ti, že jsi přišel.",
            "Naše město je krásné.",
            "Ešte chvíľu počkaj, prosím.",
            "Naše mesto je krásne a veľké.",
        ] {
            for enc in [WINDOWS_1250, ISO_8859_2] {
                assert_eq!(read_back(text, enc), text, "{}", enc.name());
            }
        }
    }

    /// Western European text is not taken for Central European, nor Hungarian for it.
    #[test]
    fn cp1252() {
        for text in [
            "C'est très bien, mais où est-il allé ?\nJe ne sais pas ce que tu as fait à la fête.",
            "¿Qué estás haciendo aquí, niño?\n¡Mañana será otro día, señor!\n¿Dónde está?",
            "Não sei o que você está fazendo.\nTrês corações e uma lição.",
            "Più tardi lo chiamerò. La città è bella.",
            "Så er det nok nu! Hør på mig, kære.",
            "Ich weiß nicht, was du für mich tun könntest.",
        ] {
            assert_eq!(read_back(text, WINDOWS_1252), text);
        }
        for text in [
            "Köszönöm, hogy eljöttél.\nEz őrültség! Azonnal el kell mennünk.",
            "Árvíztűrő tükörfúrógép.",
        ] {
            for enc in [WINDOWS_1250, ISO_8859_2] {
                assert_eq!(read_back(text, enc), text, "{}", enc.name());
            }
        }
        let text = "André, Zoé i Chloé są już żonaci, więc idźcie.";
        assert_eq!(read_back(text, WINDOWS_1250), text);
    }

    #[test]
    fn cp1250_polish() {
        let s = "Zażółć gęślą jaźń. Pchnąć w tę łódź jeża lub ośm skrzyń fig.\n";
        let enc = encoding_rs::WINDOWS_1250;
        let b = encode(s, enc, false);
        let (t, d) = decode(&b, None);
        assert_eq!(d.encoding, enc);
        assert_eq!(t, s);
    }
}
