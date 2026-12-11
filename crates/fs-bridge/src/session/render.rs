//! The script as libass takes it: all of it, one frame's lines, or one line to measure.

use fs_core::ass::SectionKind;
use fs_core::ops;
use fs_core::tags::Line;
use fs_core::tlmode;
use fs_core::{Document, Time};

use super::Session;

/// The text libass gets: without the uuencoded attachments, whose fonts the renderer
/// registers once (`Renderer::load_subs`) instead of decoding them on every edit.
/// What `Session::render_subs` hands to the render thread.
pub struct RenderSubs {
    pub(crate) doc: Document,
    /// Only the translations are shown: the script is not the document's.
    pub(crate) tl_only: bool,
    /// Not negative: the lines shown at this time are wanted, not the whole script.
    pub(crate) at_ms: i64,
}

/// The window lets go of the script it last sent when it sends the next one, by which time
/// an edit may have left this the only holder of the lines as they were.
impl Drop for RenderSubs {
    fn drop(&mut self) {
        crate::free::document(std::mem::take(&mut self.doc));
    }
}

impl RenderSubs {
    /// The script for libass. `at_ms >= 0` keeps only the lines shown at that
    /// time: Aegisub sends just those after an edit, and the whole file once
    /// another frame is wanted.
    pub(crate) fn script(&self) -> String {
        let mut doc = if self.tl_only {
            tlmode::translation_only(&self.doc)
        } else {
            self.doc.clone() // sections are shared, only the kept lines are copied
        };
        if self.at_ms >= 0 {
            // libass reads centiseconds: keep lines within 10 ms of the frame time
            let (t, slack) = (Time(self.at_ms), Time(10));
            doc.event_entries_mut().retain(|e| {
                let e = &e.event;
                !e.is_comment() && e.start <= t + slack && e.end + slack > t
            });
        }
        render_script(doc)
    }
}

impl Session {
    /// The script libass renders: in TL mode with "hide original" only the
    /// translations are shown.
    /// The subtitles for the video, taken in O(1) (the sections are shared); the render
    /// thread turns them into libass's script, so an edit never waits for a frame.
    pub fn render_subs(&self, hide_original: bool, at_ms: i64) -> Box<RenderSubs> {
        Box::new(RenderSubs {
            doc: self.ed.doc.clone(),
            tl_only: self.tl && hide_original,
            at_ms,
        })
    }

    /// The row's line alone for libass to measure: moved by the script's size into the middle of
    /// a script three times as large, so nothing of it is cut at the screen's edges, without its
    /// clips and wrapping as wide as before. Returns the script, the time in it to render, its
    /// size, where the line's anchor is in it at that time and where in the real script.
    #[allow(clippy::type_complexity)] // one caller, which takes it apart at once
    pub(crate) fn measure_script(
        &self,
        row: usize,
        at_ms: i64,
    ) -> Option<(String, i64, (i32, i32), (f64, f64), (f64, f64))> {
        let e = *self.main_events(&[row]).first()?;
        let mut doc = self.ed.doc.clone();
        let ev = doc.event(e)?.clone();
        let (w, h) = doc.play_res();
        let v = crate::visual::of_event(&doc, &ev);
        let dur = (ev.end.0 - ev.start.0).max(1);
        let at = (at_ms - ev.start.0).clamp(0, dur - 1);
        let (mut x, mut y) = (v.x, v.y);
        if v.has_move {
            // libass: no times (or none past 0) is the whole line
            let (t1, t2) = if v.t1 <= 0 && v.t2 <= 0 {
                (0, dur)
            } else {
                (v.t1, v.t2)
            };
            let u = if at <= t1 {
                0.0
            } else if at >= t2 {
                1.0
            } else {
                (at - t1) as f64 / (t2 - t1) as f64
            };
            x += (v.x2 - v.x) * u;
            y += (v.y2 - v.y) * u;
        }
        let (dx, dy) = (w as f64, h as f64);
        let mut line = Line::parse(&ops::transform_place(
            &ev.text,
            &|a, b| (a + dx, b + dy),
            false,
            (v.x, v.y),
        ));
        line.remove_tags(&["clip", "iclip"]);
        let style = doc.style(&ev.style);
        let eff = |m: i32, s: Option<i32>| if m != 0 { m } else { s.unwrap_or(0) };
        let mut one = ev.clone();
        one.text = line.to_text();
        one.kind = fs_core::EventKind::Dialogue;
        one.margin_l = eff(ev.margin_l, style.map(|s| s.margin_l)) + w;
        one.margin_r = eff(ev.margin_r, style.map(|s| s.margin_r)) + w;
        (one.start, one.end) = (Time(0), Time(dur));
        doc.retain_events(|_| false);
        let entry = doc.new_entry(one);
        doc.event_entries_mut().push(entry);
        for (k, n) in [("PlayResX", w), ("PlayResY", h)] {
            doc.set_info(k, &(3 * n).to_string());
        }
        for k in ["LayoutResX", "LayoutResY"] {
            if let Some(n) = doc.info(k).and_then(|v| v.trim().parse::<i32>().ok()) {
                doc.set_info(k, &(3 * n).to_string());
            }
        }
        Some((
            render_script(doc),
            at,
            (3 * w, 3 * h),
            (x + dx, y + dy),
            (x, y),
        ))
    }

    pub fn script_for_render(&self, hide_original: bool, at_ms: i64) -> String {
        self.render_subs(hide_original, at_ms).script()
    }

    pub fn frame_texts(&self, row: usize, text: &str, times: &[i64]) -> Vec<String> {
        let Some(r) = self.tl_row(row) else {
            return Vec::new();
        };
        crate::split::frame_texts(self.ed.doc.event(r.main()).unwrap(), text, times)
    }
}

pub(crate) fn render_script(mut doc: Document) -> String {
    (doc.sections).retain(|s| !matches!(s.kind, SectionKind::Fonts | SectionKind::Graphics));
    doc.to_ass_string()
}

#[cfg(test)]
mod tests {
    use crate::session::Session;
    use crate::session::fixtures::{ASS, session};

    #[test]
    fn a_line_is_measured_whole_past_the_screen_edges() {
        let mut s = session(ASS);
        for (i, t) in [
            r"{\an7\pos(-50,10)\bord3\shad4\p1}m 0 0 l 100 0 100 40 0 40",
            r"{\an5\move(0,0,200,0)\bord0\clip(0,0,1,1)\p1}m 0 0 l 100 0 100 40 0 40",
        ]
        .into_iter()
        .enumerate()
        {
            let mut r = s.row(i);
            r.text = t.into();
            s.set_row(i, &r, "");
        }
        let mut r = crate::media::Renderer::new().unwrap();
        // within the pixel libass's antialiasing may add
        let near = |a: Vec<f64>, b: [f64; 10]| {
            a.len() == 10 && a.iter().zip(b).all(|(x, y)| (x - y).abs() <= 1.0)
        };
        // past the left edge, the shadow left out, the border around the text alone
        assert!(near(
            r.line_box(&s, 0, 1500),
            [-3.0, -3.0, 103.0, 43.0, 0.0, 0.0, 100.0, 40.0, -50.0, 10.0]
        ));
        // centred on wherever the move has taken it, the clip left out
        assert!(near(
            r.line_box(&s, 1, 3500),
            [
                -50.0, -20.0, 50.0, 20.0, -50.0, -20.0, 50.0, 20.0, 100.0, 0.0
            ]
        ));
    }

    #[test]
    fn render_script_of_one_frame_keeps_its_lines() {
        let s = session(ASS);
        let text = s.script_for_render(false, 3500);
        assert!(text.contains(",,two") && !text.contains(",,one") && !text.contains(",,three"));
        assert!(text.contains("Style: Default"));
        // the end of a line (centisecond-rounded) still counts within 10 ms
        assert!(s.script_for_render(false, 1995).contains(",,one"));
        assert_eq!(s.script_for_render(false, -1), s.ed.doc.to_ass_string());
        // embedded fonts go to libass once, not in every script it parses
        let mut s = session(ASS);
        s.ed.doc.attach(true, "F.ttf", &[7; 300]);
        s.ed.doc.attach(false, "p.png", b"png");
        for at in [-1, 3500] {
            let text = s.script_for_render(false, at);
            assert!(
                !text.contains("[Fonts]")
                    && !text.contains("[Graphics]")
                    && text.contains("[Events]")
            );
        }
    }

    /// A script libass holds is brought up to date by its changed lines, edit after edit, and
    /// draws as the same script read anew does: also where lines pushed each other out of the
    /// way before the edit, which libass remembers of a script it keeps.
    #[test]
    fn a_script_kept_up_by_its_changed_lines_draws_as_one_read_anew() {
        use crate::media::{Renderer, ScriptLoad};
        // drawings, which need no font: two that meet at the bottom, one placed, one in the middle
        const SCRIPT: &str = "[Script Info]\nScriptType: v4.00+\nPlayResX: 640\nPlayResY: 360\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\nStyle: Default,Arial,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\nStyle: Top,Arial,30,&H0000FFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,0,8,10,10,10,1\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,,{\\p1}m 0 0 l 200 0 200 30 0 30\nDialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,,{\\c&H0000FF&}{\\p1}m 0 0 l 200 0 200 30 0 30\nComment: 0,0:00:01.00,0:00:06.00,Default,,0,0,0,,{\\p1}m 0 0 l 200 0 200 30 0 30\nDialogue: 1,0:00:02.00,0:00:05.00,Top,,0,0,0,,{\\an7\\pos(20,20)}{\\p1}m 0 0 l 200 0 200 30 0 30\nDialogue: 0,0:00:04.00,0:00:06.00,Default,,0,0,0,,{\\an5}{\\p1}m 0 0 l 200 0 200 30 0 30\nDialogue: 0,0:00:05.00,0:00:06.00,Top,,0,0,0,,last line\n";
        let (w, h) = (640usize, 360usize);
        let frame = |r: &mut Renderer, ms: i64| {
            let mut rgba = vec![0u8; w * h * 4];
            r.overlay(ms, w, h, w, h, &mut rgba).unwrap();
            rgba
        };
        let times = [500, 1500, 2500, 3500, 4500, 5500];
        let mut s = session(SCRIPT);
        let mut kept = Renderer::new().unwrap();
        kept.load_subs(&s.render_subs(false, -1)).unwrap();
        assert!(kept.keeps_up());
        assert!(
            times
                .iter()
                .any(|&ms| frame(&mut kept, ms).iter().any(|&p| p != 0))
        );
        // the script goes to `kept` as the window sends it (`at`: right after an edit, the frame
        // shown; -1: the whole of it), and every frame is compared with a renderer's that reads it
        let check = |kept: &mut Renderer, s: &Session, at: i64, how: ScriptLoad, what: &str| {
            kept.load_subs(&s.render_subs(false, at)).unwrap();
            assert_eq!(kept.last_load, how, "{what}");
            let mut anew = Renderer::new().unwrap();
            anew.load_subs(&s.render_subs(false, -1)).unwrap();
            for &ms in times
                .iter()
                .filter(|&&ms| how != ScriptLoad::Frame || ms == at)
            {
                assert!(
                    frame(kept, ms) == frame(&mut anew, ms),
                    "{what}: the frame at {ms} ms"
                );
            }
        };
        let patched = ScriptLoad::Patched;
        // a line's text, as it is typed
        let mut r = s.row(1);
        r.text = r.text.replace("200 0 200", "300 0 300");
        s.set_row(1, &r, "type");
        check(&mut kept, &s, 1500, patched, "text");
        // its times and layer
        (r.start, r.end, r.layer) = (1500, 4500, 2);
        s.set_row(1, &r, "");
        check(&mut kept, &s, 1500, patched, "times");
        check(&mut kept, &s, -1, patched, "the same script again");
        // the line under it becomes a comment: the one above comes down
        let mut first = s.row(0);
        first.comment = true;
        s.set_row(0, &first, "");
        check(&mut kept, &s, 2500, patched, "a line commented out");
        // the comment becomes a line
        let mut note = s.row(2);
        note.comment = false;
        s.set_row(2, &note, "");
        check(&mut kept, &s, -1, patched, "a comment made a line");
        // lines come, go and move
        assert_eq!(s.duplicate_rows(&[3, 4]).len(), 2);
        check(&mut kept, &s, 4500, patched, "duplicated");
        s.delete_rows(&[1]);
        check(&mut kept, &s, 2500, patched, "deleted");
        s.move_rows(&[0], 3);
        check(&mut kept, &s, -1, patched, "moved");
        let new = s.insert_row(2, 500, 5500);
        let mut r = s.row(new);
        r.text = "{\\p1}m 0 0 l 120 0 120 90 0 90".into();
        s.set_row(new, &r, "");
        check(&mut kept, &s, 500, patched, "inserted");
        s.sort_rows(0, false, &[]);
        check(&mut kept, &s, -1, patched, "sorted");
        for _ in 0..3 {
            assert!(s.undo());
        }
        check(&mut kept, &s, 3500, patched, "undone");
        // more than the picture waits for right after an edit: the frame's lines first, the
        // whole script by its changed lines when another frame is wanted
        let long = format!(
            "{{{}}}{}",
            "x".repeat(crate::media::SOON_BYTES),
            "{\\p1}m 0 0 l 200 0 200 30 0 30"
        );
        s.set_texts(&[0, 1], &[long.clone(), long], "Long lines");
        check(&mut kept, &s, 2500, ScriptLoad::Frame, "much changed");
        check(&mut kept, &s, -1, patched, "much changed, whole");
        // anything but the lines: read anew, and kept up again from there
        s.set_info_value("PlayResX", "1280", "");
        check(&mut kept, &s, 2500, ScriptLoad::Frame, "a property");
        check(&mut kept, &s, -1, ScriptLoad::Read, "a property, whole");
        assert!(kept.keeps_up());
        let mut r = s.row(2);
        r.text = "{\\p1}m 0 0 l 120 0 120 90 0 90".into();
        s.set_row(2, &r, "");
        check(&mut kept, &s, 2500, patched, "text after a property");
        // every line gone but the one a script always has
        let all: Vec<usize> = (0..s.row_count()).collect();
        s.delete_rows(&all);
        check(&mut kept, &s, -1, patched, "emptied");
    }

    /// A script libass reads otherwise than the document has it is read anew after every edit:
    /// a time spelled its own way, a line that is not `Dialogue:` to the letter.
    #[test]
    fn a_script_libass_reads_its_own_way_is_not_kept_up() {
        use crate::media::{Renderer, ScriptLoad};
        for odd in ["0,0:00:01.5,0:00:03.00", "0,0:00:01.00,0:00:03.00"] {
            let kind = if odd.contains("1.5") {
                "Dialogue"
            } else {
                "dialogue"
            };
            let mut s = session(&ASS.replace(
                "Dialogue: 0,0:00:01.00,0:00:02.00",
                &format!("{kind}: {odd}"),
            ));
            let mut r = Renderer::new().unwrap();
            r.load_subs(&s.render_subs(false, -1)).unwrap();
            assert!(!r.keeps_up(), "{kind}: {odd}");
            let mut row = s.row(1);
            row.text = "changed".into();
            s.set_row(1, &row, "");
            r.load_subs(&s.render_subs(false, 3500)).unwrap();
            assert_eq!(r.last_load, ScriptLoad::Frame);
            r.load_subs(&s.render_subs(false, -1)).unwrap();
            assert_eq!(r.last_load, ScriptLoad::Read);
        }
    }
}
