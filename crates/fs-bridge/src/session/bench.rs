//! How long what the window asks of a session takes on a real script, all of its lines at once:
//! FSED_BENCH_SUBS=script.ass cargo test --release -p fs-bridge bench_ops -- --ignored --nocapture

use std::time::{Duration, Instant};

use super::Session;
use crate::ffi::{
    ConvertSpec, ExportSpec, FilterSpec, FindSpec, PostSpec, ResampleSpec, ShiftSpec,
};

/// Runs `op` on the script as it was read (what it changed is undone), three times or as many as
/// fit in a second, and notes the best.
fn time(
    s: &mut Session,
    times: &mut Vec<(Duration, String)>,
    what: &str,
    mut op: impl FnMut(&mut Session),
) {
    let (mut best, mut undo) = (Duration::MAX, Duration::ZERO);
    let begun = Instant::now();
    for run in 0..3 {
        if run > 0 && begun.elapsed() > Duration::from_secs(1) {
            break;
        }
        let t = Instant::now();
        op(s);
        best = best.min(t.elapsed());
        let t = Instant::now();
        while s.can_undo() && s.undo() {}
        undo = undo.max(t.elapsed());
    }
    times.push((best, what.to_owned()));
    if undo > Duration::from_millis(100) {
        times.push((undo, format!("undo of: {what}")));
    }
}

#[test]
#[ignore = "a measurement, not a check"]
fn bench_ops() {
    let Ok(path) = std::env::var("FSED_BENCH_SUBS") else {
        return;
    };
    let mut s = Session::default();
    s.open(&path).unwrap();
    let n = s.row_count();
    let all: Vec<usize> = (0..n).collect();
    let texts: Vec<String> = all.iter().map(|&r| s.row(r).text).collect();
    let dir = std::env::temp_dir().join(format!("fsb-bench-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = |name: &str| dir.join(name).to_string_lossy().into_owned();
    let mut t = Vec::new();
    let t = &mut t;

    let one = [n / 2];
    let mut typed = 0;
    time(&mut s, t, "a character typed", |s| {
        let mut row = s.row(n / 2);
        typed += 1;
        row.text.push_str(&typed.to_string());
        s.set_row(n / 2, &row, "");
        s.column_info();
        s.filter(&FilterSpec::default());
    });
    time(&mut s, t, "columns", |s| {
        s.set_rows_field(&one, "layer", "7");
        s.column_info();
    });
    time(&mut s, t, "row_spans", |s| drop(s.row_spans()));
    time(&mut s, t, "all rows read", |s| {
        all.iter().for_each(|&r| drop(s.row(r)));
    });
    for (field, value) in [
        ("style", "Other"),
        ("actor", "A"),
        ("layer", "5"),
        ("text", "x"),
    ] {
        time(&mut s, t, &format!("set {field}"), |s| {
            s.set_rows_field(&all, field, value)
        });
    }
    time(&mut s, t, "set_texts", |s| s.set_texts(&all, &texts, "x"));
    time(&mut s, t, "clear_text_keep_tags", |s| {
        s.clear_text_keep_tags(&all)
    });
    time(&mut s, t, "duplicate", |s| {
        s.duplicate_rows(&all);
    });
    time(&mut s, t, "delete", |s| s.delete_rows(&all));
    time(&mut s, t, "delete every other", |s| {
        s.delete_rows(&all.iter().copied().step_by(2).collect::<Vec<_>>())
    });
    time(&mut s, t, "insert", |s| {
        s.insert_row(n / 2, 0, 1000);
    });
    time(&mut s, t, "swap", |s| s.swap_rows(0, n - 1));
    time(&mut s, t, "move a line", |s| {
        s.move_rows(&one, 1);
    });
    for (key, what) in ["start", "end", "style", "actor", "effect", "layer", "text"]
        .iter()
        .enumerate()
    {
        time(&mut s, t, &format!("sort by {what}"), |s| {
            s.sort_rows(key as u8, false, &[])
        });
    }
    let mut copied = String::new();
    time(&mut s, t, "copy", |s| copied = s.copy_rows(&all));
    time(&mut s, t, "paste", |s| {
        s.paste_rows(n / 2, &copied);
    });
    time(&mut s, t, "paste over", |s| {
        s.paste_over(&all, &copied, 2047);
    });
    time(&mut s, t, "overlapping, rows_at, row_near", |s| {
        s.overlapping(n / 2);
        s.rows_at(600_000);
        s.row_near(600_000);
    });
    let ids = s.row_ids(&all);
    time(&mut s, t, "rows_of_ids", |s| drop(s.rows_of_ids(&ids)));
    let mut other = Session::default();
    other.open(&path).unwrap();
    other.set_rows_field(&all, "text", "x");
    time(&mut s, t, "compare", |s| {
        s.compare(&other, &all, &all, true, true);
    });

    for (what, spec) in [
        (
            "plain",
            FindSpec {
                pattern: "zzqq".into(),
                ..Default::default()
            },
        ),
        (
            "regex",
            FindSpec {
                pattern: r"[a-z]+zq\d".into(),
                regex: true,
                ..Default::default()
            },
        ),
        (
            "shown text",
            FindSpec {
                pattern: "e".into(),
                replacement: "E".into(),
                skip_tags: true,
                ..Default::default()
            },
        ),
        (
            "tags only",
            FindSpec {
                pattern: "pos".into(),
                replacement: "org".into(),
                skip_text: true,
                ..Default::default()
            },
        ),
    ] {
        time(&mut s, t, &format!("find next, {what}"), |s| {
            s.find_next(&spec, 0, false, 0).unwrap();
        });
        time(&mut s, t, &format!("find all, {what}"), |s| {
            s.find_all(&spec).unwrap();
        });
        time(&mut s, t, &format!("20,000 matches, {what}"), |s| {
            s.find_matches(&spec, 20_000).unwrap();
        });
        time(&mut s, t, &format!("replace all, {what}"), |s| {
            s.replace_all(&spec).unwrap();
        });
    }

    for tag in ["pos", "fs", "blur", "fscx,fscy", "c"] {
        time(&mut s, t, &format!("adjust \\{tag}"), |s| {
            s.adjust_tag(&all, &texts, tag, 0, &[1.0, 1.0], "")
        });
    }
    for mode in [0, 3, 5] {
        time(&mut s, t, &format!("hydra {mode}"), |s| {
            s.hydra(&all, 0, &texts, "blur", mode, &[3.0], &[1.0], -1, -1, "")
        });
    }
    time(&mut s, t, "transform_places", |s| {
        s.transform_places(&all, 100.0, 100.0, 1.1, 1.1, 5.0, "")
    });
    time(&mut s, t, "set_tags", |s| {
        s.set_tags(&all, r"\pos(1,2)", "")
    });
    time(&mut s, t, "remove_tags", |s| {
        s.remove_tags(&all, "blur,pos", "")
    });
    for (what, bits) in [("positions", 7), ("everything", 63)] {
        time(&mut s, t, &format!("shift {what}"), |s| {
            s.shift_positions(&all, 3.0, 4.0, bits, "")
        });
    }
    time(&mut s, t, "resample", |s| {
        s.resample(&ResampleSpec {
            from_x: 1920,
            from_y: 1080,
            to_x: 1280,
            to_y: 720,
            from_matrix: "TV.601".into(),
            to_matrix: "TV.709".into(),
            ..Default::default()
        })
    });

    let frames: Vec<i64> = (0..40_000).map(|f| f * 1001 / 24).collect();
    for lines in 0..=5 {
        time(&mut s, t, &format!("shift times, lines {lines}"), |s| {
            s.shift(
                &ShiftSpec {
                    amount: 10,
                    lines,
                    selected: all.clone(),
                    active: n / 2,
                    styles: vec!["Default".into()],
                    tag_times: true,
                    end_fix: 2,
                    ..Default::default()
                },
                &frames,
            );
        });
    }
    time(&mut s, t, "shift times by frames", |s| {
        s.shift(
            &ShiftSpec {
                amount: 10,
                frames: true,
                ..Default::default()
            },
            &frames,
        );
    });
    time(&mut s, t, "make_continuous", |s| {
        s.make_continuous(&all, true)
    });
    time(&mut s, t, "post_process", |s| {
        s.post_process(
            &PostSpec {
                lead_in: 100,
                lead_out: 100,
                adjacent: 300,
                overlap: 100,
                bias: 0.5,
                kf_before_start: 200,
                kf_after_start: 200,
                kf_before_end: 200,
                kf_after_end: 200,
                snap_keyframes: true,
                rows: all.clone(),
            },
            &(0..500).map(|k| k * 80).collect::<Vec<_>>(),
            &frames,
        )
    });
    time(&mut s, t, "change_fps", |s| {
        s.change_fps("23.976", "25", &frames).unwrap()
    });
    time(&mut s, t, "recombine", |s| {
        s.recombine_rows(&all);
    });
    time(&mut s, t, "split_by_karaoke", |s| {
        s.split_by_karaoke(&all);
    });
    time(&mut s, t, "join", |s| {
        s.join_rows(&all, 0);
    });

    let mut style = s.styles()[0].clone();
    style.name.push('!');
    time(&mut s, t, "rename a style", |s| {
        s.set_style(0, &style, true)
    });
    time(&mut s, t, "style_in_use", |s| {
        s.style_in_use("nowhere");
    });
    time(&mut s, t, "clean_styles", |s| drop(s.clean_styles()));
    time(&mut s, t, "fonts used", |s| drop(s.font_uses()));
    time(&mut s, t, "make_tree and back", |s| {
        s.make_tree(&all, "x");
        s.tree_hidden();
        s.toggle_tree(0);
        s.remove_tree(0);
    });
    time(&mut s, t, "translation on, all doubtful, off", |s| {
        s.tl_enable(true);
        s.set_doubtful(&all, true);
        s.tl_enable(false);
    });
    time(&mut s, t, "words of every line", |_| {
        for text in &texts {
            crate::spell::words(text);
        }
    });
    let rate = ExportSpec {
        fps_from: "25".into(),
        fps_to: "24".into(),
        ..Default::default()
    };
    time(&mut s, t, "lossless as SRT", |s| {
        s.lossless("x.srt");
    });
    time(&mut s, t, "export as SRT", |s| {
        s.export_copy(&file("a.srt"), &rate, &[]).unwrap()
    });
    time(&mut s, t, "autosave", |s| {
        s.autosave(&file("b.ass")).unwrap()
    });
    time(&mut s, t, "save", |s| s.save(&file("c.ass")).unwrap());
    time(&mut s, t, "convert to SRT", |s| {
        s.convert_with("SRT", &ConvertSpec::default()).unwrap()
    });

    std::fs::remove_dir_all(&dir).ok();
    t.sort_by_key(|x| std::cmp::Reverse(x.0));
    eprintln!("{n} rows, slowest first:");
    for (d, what) in t.iter() {
        eprintln!("{:9.1} ms  {what}", d.as_secs_f64() * 1e3);
    }
}
