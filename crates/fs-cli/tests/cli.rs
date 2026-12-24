//! End-to-end tests of the `fsed` binary on real files.

use std::path::{Path, PathBuf};
use std::process::Command;

fn fsed() -> Command {
    Command::new(env!("CARGO_BIN_EXE_fsed"))
}

fn corpus(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/corpus")
        .join(name)
}

fn run(cmd: &mut Command) -> (bool, String, String) {
    let o = cmd.output().unwrap();
    (
        o.status.success(),
        String::from_utf8_lossy(&o.stdout).into_owned(),
        String::from_utf8_lossy(&o.stderr).into_owned(),
    )
}

#[test]
fn roundtrip_corpus() {
    let dir = corpus("aegisub");
    let files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .collect();
    let (ok, out, _) = run(fsed().arg("roundtrip").args(&files));
    assert!(ok, "{out}");
    assert_eq!(
        out.lines().filter(|l| l.starts_with("OK")).count(),
        files.len()
    );
}

#[test]
fn info_and_lines() {
    let f = corpus("aegisub/ass-format-tests.ass");
    let (ok, out, _) = run(fsed().arg("info").arg(&f));
    assert!(ok);
    assert!(out.contains("PlayRes:     640x480"), "{out}");
    assert!(out.contains("Styles:      2"));
    let (ok, out, _) = run(fsed().args(["lines", "--style", "Alt", "--strip"]).arg(&f));
    assert!(ok);
    assert_eq!(out.lines().count(), 4, "{out}");
}

#[test]
fn shift_then_shift_back_is_identity() {
    let dir = tempfile::tempdir().unwrap();
    let src = corpus("aegisub/ass-format-tests.ass");
    let a = dir.path().join("a.ass");
    let b = dir.path().join("b.ass");
    let (ok, _, err) = run(fsed()
        .args(["shift", "--by", "1.5s"])
        .arg(&src)
        .arg("-o")
        .arg(&a));
    assert!(ok, "{err}");
    assert!(err.contains("shifted"));
    let (ok, _, _) = run(fsed()
        .args(["shift", "--by", "-1.5s"])
        .arg(&a)
        .arg("-o")
        .arg(&b));
    assert!(ok);
    assert_eq!(std::fs::read(&b).unwrap(), std::fs::read(&src).unwrap());
}

#[test]
fn frame_shift_with_vfr_timecodes() {
    let dir = tempfile::tempdir().unwrap();
    let src = corpus("aegisub/ass-format-tests.ass");
    let tc = corpus("vfr/v1_mode5.txt");
    let a = dir.path().join("a.ass");
    let b = dir.path().join("b.ass");
    assert!(
        run(fsed()
            .args(["shift", "--frames", "10", "--timecodes"])
            .arg(&tc)
            .arg(&src)
            .arg("-o")
            .arg(&a))
        .0
    );
    assert!(
        run(fsed()
            .args(["shift", "--frames", "-10", "--timecodes"])
            .arg(&tc)
            .arg(&a)
            .arg("-o")
            .arg(&b))
        .0
    );
    // frame-exact shifting is reversible on frame-aligned times
    let orig = fs_formats::load_file(&src, &Default::default())
        .unwrap()
        .doc;
    let back = fs_formats::load_file(&b, &Default::default()).unwrap().doc;
    let fr =
        fs_core::vfr::Framerate::parse_timecodes(&std::fs::read_to_string(&tc).unwrap()).unwrap();
    use fs_core::vfr::TimeType::*;
    for (x, y) in orig.events().iter().zip(back.events()) {
        assert_eq!(
            fr.frame_at_time(x.event.start.ms(), Start),
            fr.frame_at_time(y.event.start.ms(), Start)
        );
        assert_eq!(
            fr.frame_at_time(x.event.end.ms(), End),
            fr.frame_at_time(y.event.end.ms(), End)
        );
    }
}

#[test]
fn convert_to_srt_and_microdvd() {
    let dir = tempfile::tempdir().unwrap();
    let src = corpus("aegisub/ass-format-tests.ass");
    let srt = dir.path().join("x.srt");
    let sub = dir.path().join("x.sub");
    assert!(run(fsed().arg("convert").arg(&src).arg("-o").arg(&srt)).0);
    assert!(
        run(fsed()
            .arg("convert")
            .arg(&src)
            .arg("-o")
            .arg(&sub)
            .args(["--output-fps", "25"]))
        .0
    );
    let s = std::fs::read_to_string(&srt).unwrap();
    assert!(s.contains("00:00:00,000 --> 00:00:05,000"), "{s}");
    let m = std::fs::read_to_string(&sub).unwrap();
    assert!(
        m.trim_start_matches('\u{feff}').starts_with("{1}{1}25"),
        "{m}"
    );
    let (ok, out, _) = run(fsed().arg("info").arg(&sub));
    assert!(ok);
    assert!(out.contains("MicroDVD"));
}

#[test]
fn translation_paste_and_status() {
    let dir = tempfile::tempdir().unwrap();
    let src = corpus("aegisub/ass-format-tests.ass");
    let txt = dir.path().join("tl.txt");
    let out = dir.path().join("tl.ass");
    std::fs::write(&txt, "Pierwsza\nDruga\n").unwrap();
    let (ok, _, err) = run(fsed()
        .args(["tl", "paste"])
        .arg(&src)
        .arg(&txt)
        .arg("-o")
        .arg(&out));
    assert!(ok, "{err}");
    let (ok, s, _) = run(fsed().args(["tl", "status"]).arg(&out));
    assert!(ok);
    assert!(s.contains("translated: 2"), "{s}");
    let text = std::fs::read_to_string(&out).unwrap();
    assert!(text.contains("TLMode: Yes"));
    assert!(text.contains("Style: TLmode,"));
}

#[test]
fn check_reports_problems() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("bad.ass");
    std::fs::write(
        &f,
        "[Script Info]\nScriptType: v4.00+\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:02.00,0:00:01.00,Nope,,0,0,0,,x\n",
    )
    .unwrap();
    let (ok, out, _) = run(fsed().arg("check").arg(&f));
    assert!(!ok);
    assert!(out.contains("end before start"));
    assert!(out.contains("unknown style 'Nope'"));
}

#[test]
fn frame_conversion() {
    let (ok, out, _) = run(fsed().args(["frame", "f24", "--fps", "23.976"]));
    assert!(ok);
    assert!(out.contains("exact: 0:00:01.001"), "{out}");
    let (ok, out, _) = run(fsed().args(["frame", "0:00:01.001", "--fps", "24000/1001"]));
    assert!(ok);
    assert!(out.contains("frame (exact): 24"), "{out}");
}

#[cfg(feature = "lua")]
#[test]
fn lua_runs_kara_templater() {
    let auto = Path::new(env!("CARGO_MANIFEST_DIR")).join("../fs-automation");
    let script = auto.join("automation/autoload/kara-templater.lua");
    let file = auto.join("tests/aegisub/automation/kara-templater-retime.ass");
    let user = tempfile::tempdir().unwrap();
    let (ok, out, err) = run(fsed()
        .arg("lua")
        .arg(&script)
        .arg("--user")
        .arg(user.path()));
    assert!(ok, "{err}");
    assert!(out.contains("Apply karaoke template"), "{out}");
    let (ok, out, err) = run(fsed()
        .arg("lua")
        .arg(&script)
        .arg(&file)
        .args(["--macro", "Apply karaoke template", "--user"])
        .arg(user.path()));
    assert!(ok, "{err}");
    assert_eq!(
        out.lines().filter(|l| l.contains(",fx,")).count(),
        27,
        "{out}"
    );
}

#[test]
fn edits_keep_the_files_frame_rate_encoding_and_format() {
    let dir = tempfile::tempdir().unwrap();
    // MicroDVD keeps the rate it declares, and gains no header it did not have
    let sub = dir.path().join("a.sub");
    std::fs::write(&sub, "{1}{1}25\r\n{25}{50}one\r\n{100}{125}two\r\n").unwrap();
    let (ok, out, err) = run(fsed().args(["shift", "--by", "0"]).arg(&sub));
    assert!(ok, "{err}");
    assert_eq!(out, "{1}{1}25\r\n{25}{50}one\r\n{100}{125}two\r\n");
    std::fs::write(&sub, "{24}{48}one\r\n").unwrap();
    let (ok, out, err) = run(fsed().args(["shift", "--by", "0"]).arg(&sub));
    assert!(ok, "{err}");
    assert_eq!(out, "{24}{48}one\r\n");

    // a character the file's encoding lacks: UTF-8, not "&#9834;"
    let srt = dir.path().join("a.srt");
    let text = "1\r\n00:00:01,000 --> 00:00:02,000\r\nża x\r\n";
    std::fs::write(&srt, encoding_rs::WINDOWS_1250.encode(text).0).unwrap();
    let (ok, _, err) = run(fsed()
        .args(["replace", "--find", "x", "--replace", "♪", "--in-place"])
        .arg(&srt));
    assert!(ok, "{err}");
    assert!(err.contains("UTF-8"), "{err}");
    let written = String::from_utf8(std::fs::read(&srt).unwrap()).unwrap();
    assert!(written.contains("ża ♪"), "{written}");

    // one format under the name of another is refused; the same format is not
    let named_ass = dir.path().join("b.ass");
    let (ok, _, err) = run(fsed()
        .args(["shift", "--by", "1s"])
        .arg(&srt)
        .arg("-o")
        .arg(&named_ass));
    assert!(!ok && err.contains("fsed convert"), "{err}");
    assert!(!named_ass.exists());
    let (ok, _, err) = run(fsed()
        .args([
            "shift",
            "--by",
            "1s",
            "--from-line",
            "1",
            "--after",
            "0:00:01.00",
        ])
        .arg(&srt));
    assert!(!ok && err.contains("cannot be used with"), "{err}");
}

/// A file in a simple format comes back byte for byte when nothing was edited; an edit says what
/// it costs, and MicroDVD keeps its control codes.
#[test]
fn simple_formats_do_not_lose_in_silence() {
    let dir = tempfile::tempdir().unwrap();
    let srt = dir.path().join("a.srt");
    let text = "7\n00:00:01,000 --> 00:00:02,000 X1:5\n{\\pos(10,20)}a {note}\n\nb\n\n";
    let vtt = dir.path().join("a.vtt");
    let cues = "WEBVTT - title\n\nSTYLE\n::cue { color: red }\n\nintro\n\
                00:01.000 --> 00:02.000 line:20%\n<v Bob>Hi</v>\n";
    for (file, text, lost) in [
        (
            &srt,
            text,
            &["\\pos", "braces", "blank lines", "positions"][..],
        ),
        (
            &vtt,
            cues,
            &["header", "STYLE", "cue names", "line:20%", "<v>"],
        ),
    ] {
        std::fs::write(file, text).unwrap();
        for args in [
            &["replace", "--find", "zzz", "--replace", "x", "--in-place"][..],
            &["shift", "--by", "0ms", "--in-place"],
        ] {
            let (ok, _, err) = run(fsed().args(args).arg(file));
            assert!(ok && !err.contains("without"), "{err}");
            assert_eq!(std::fs::read_to_string(file).unwrap(), text);
        }
        let (ok, _, err) = run(fsed().args(["shift", "--by", "1s"]).arg(file));
        assert!(ok, "{err}");
        for what in lost {
            assert!(err.contains(what), "{what}: {err}");
        }
    }

    let sub = dir.path().join("a.sub");
    std::fs::write(
        &sub,
        "{1}{1}25\n{25}{50}{c:$0000FF}{y:b}red|{y:i}it\n{75}{100}x\n",
    )
    .unwrap();
    let (ok, out, err) = run(fsed()
        .args(["replace", "--find", "x", "--replace", "z"])
        .arg(&sub));
    assert!(ok && !err.contains("without"), "{err}");
    assert_eq!(
        out,
        "{1}{1}25\n{25}{50}{y:b}{c:$0000FF}red|{y:i}it\n{75}{100}z\n"
    );
}

/// What only a script holds is refused on another format, before anything is written.
#[test]
fn script_only_commands_refuse_other_formats() {
    let dir = tempfile::tempdir().unwrap();
    let (srt, txt) = (dir.path().join("a.srt"), dir.path().join("t.txt"));
    let text = "1\n00:00:01,000 --> 00:00:02,000\na\n\n";
    std::fs::write(&srt, text).unwrap();
    std::fs::write(&txt, "b\n").unwrap();
    for args in [
        vec!["tl".as_ref(), "enable".as_ref(), srt.as_os_str()],
        vec![
            "tl".as_ref(),
            "paste".as_ref(),
            srt.as_os_str(),
            txt.as_os_str(),
        ],
        vec![
            "resample".as_ref(),
            srt.as_os_str(),
            "--to".as_ref(),
            "100x100".as_ref(),
        ],
    ] {
        let (ok, _, err) = run(fsed().args(&args).arg("--in-place"));
        assert!(!ok && err.contains("fsed convert"), "{args:?}: {err}");
        assert_eq!(std::fs::read_to_string(&srt).unwrap(), text);
    }
}

/// The editing commands take the load options: MicroDVD's frame rate and the encoding.
#[test]
fn edits_take_load_options() {
    let dir = tempfile::tempdir().unwrap();
    let sub = dir.path().join("a.sub");
    std::fs::write(&sub, "{25}{50}one\n").unwrap();
    let shift = |extra: &[&str]| run(fsed().args(["shift", "--by", "10s"]).args(extra).arg(&sub));
    let (ok, out, err) = shift(&["--input-fps", "25"]);
    assert!(ok && err == "shifted 1 line(s)\n", "{err}");
    assert_eq!(out, "{275}{300}one\n");
    let (ok, _, err) = shift(&[]);
    assert!(ok && err.contains("--input-fps"), "{err}");

    let srt = dir.path().join("a.srt");
    let bytes = |t: &str| {
        let cue = format!("1\n00:00:01,000 --> 00:00:02,000\n{t}\n\n");
        encoding_rs::WINDOWS_1250.encode(&cue).0.into_owned()
    };
    for (text, extra) in [
        ("Są tu łóżka.", &[][..]),
        ("Naše", &["--encoding", "windows-1250"]),
    ] {
        std::fs::write(&srt, bytes(text)).unwrap();
        let (ok, _, err) = run(fsed()
            .args(["replace", "--find", "a", "--replace", "ą", "--in-place"])
            .args(extra)
            .arg(&srt));
        assert!(ok, "{err}");
        let written = std::fs::read(&srt).unwrap();
        assert_eq!(written, bytes(&text.replace('a', "ą")), "{text}");
    }
}

/// A negative time is a value, not an option; what is no time is refused.
#[test]
fn negative_times() {
    let dir = tempfile::tempdir().unwrap();
    let ass = dir.path().join("a.ass");
    let script = "[Script Info]\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, \
                  MarginV, Effect, Text\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a-b\n";
    std::fs::write(&ass, script).unwrap();
    let edit = |args: &[&str]| run(fsed().args(args).arg(&ass));
    let (ok, out, err) = edit(&["postprocess", "--lead-in", "-100ms", "--lead-out", "-50ms"]);
    assert!(ok && out.contains("0:00:01.10,0:00:01.95"), "{out}{err}");
    let (ok, out, err) = edit(&["shift", "--by", "1s", "--after", "-1s"]);
    assert!(ok && out.contains("0:00:02.00,0:00:03.00"), "{out}{err}");
    let (ok, out, err) = edit(&["replace", "--find", "-b", "--replace", "-c"]);
    assert!(ok && out.contains(",,a-c"), "{out}{err}");
    for args in [
        &["frame", "-1s", "--fps", "25"][..],
        &["frame", "--fps", "25", "-1s"],
    ] {
        let (ok, out, err) = run(fsed().args(args));
        assert!(ok && out.contains("frame (exact): -25"), "{out}{err}");
    }
    for (args, why) in [
        (&["shift", "--by", "NaNs"][..], "invalid time"),
        (&["shift", "--by", "infs"], "invalid time"),
        (&["shift", "--by", "-1e30s"], "invalid time"),
        (&["postprocess", "--snap", "-5ms"], "must not be negative"),
        (
            &["postprocess", "--adjacent", "-5ms"],
            "must not be negative",
        ),
    ] {
        let (ok, out, err) = edit(args);
        assert!(
            !ok && out.is_empty() && err.contains(why),
            "{args:?}: {err}"
        );
    }
}

/// `check` and `roundtrip` need files, and go on past one they cannot read.
#[test]
fn checking_commands_see_every_file() {
    let dir = tempfile::tempdir().unwrap();
    let good = corpus("aegisub/ass-format-tests.ass");
    for cmd in ["check", "roundtrip"] {
        let none = fsed().arg(cmd).output().unwrap();
        assert_eq!(none.status.code(), Some(2), "{cmd}");
        let o = fsed()
            .arg(cmd)
            .arg(dir.path().join("nope.ass"))
            .arg(&good)
            .output()
            .unwrap();
        assert_eq!(o.status.code(), Some(2), "{cmd}");
        let (out, err) = (
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr),
        );
        assert!(out.contains("ass-format-tests.ass"), "{cmd}: {out}");
        // the system's words once
        assert_eq!(err.matches("(os error 2)").count(), 1, "{cmd}: {err}");
    }
}

/// `--in-place` on a read-only file says that it is one.
#[test]
fn read_only_file_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let ass = dir.path().join("a.ass");
    std::fs::copy(corpus("aegisub/ass-format-tests.ass"), &ass).unwrap();
    let before = std::fs::read(&ass).unwrap();
    let mut perm = std::fs::metadata(&ass).unwrap().permissions();
    perm.set_readonly(true);
    std::fs::set_permissions(&ass, perm.clone()).unwrap();
    let (ok, _, err) = run(fsed().args(["shift", "--by", "1s", "--in-place"]).arg(&ass));
    assert!(!ok && err.matches("read-only").count() == 2, "{err}");
    assert_eq!(std::fs::read(&ass).unwrap(), before);
    #[allow(clippy::permissions_set_readonly_false)]
    perm.set_readonly(false);
    std::fs::set_permissions(&ass, perm).unwrap();
}

/// `-o` puts a whole file in place of the old one and leaves nothing beside it; a device is written to.
#[test]
fn output_file_replaces_the_old_one() {
    let dir = tempfile::tempdir().unwrap();
    let (input, out) = (dir.path().join("a.ass"), dir.path().join("b.ass"));
    let script = "[Script Info]\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, \
                  MarginV, Effect, Text\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\n";
    std::fs::write(&input, script).unwrap();
    std::fs::write(&out, "x".repeat(5000)).unwrap();
    let shift = |to: &Path| {
        run(fsed()
            .args(["shift", "--by", "1s"])
            .arg(&input)
            .arg("-o")
            .arg(to))
    };
    let (ok, _, err) = shift(&out);
    assert!(ok, "{err}");
    let written = std::fs::read_to_string(&out).unwrap();
    assert_eq!(
        written,
        script.replace("0:00:01.00,0:00:02.00", "0:00:02.00,0:00:03.00")
    );
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
    let (ok, _, err) = shift(Path::new(if cfg!(windows) { "NUL" } else { "/dev/null" }));
    assert!(ok, "{err}");
}

/// What would spoil a script is refused, with the reason, and nothing is written.
#[test]
fn nonsense_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let src = corpus("aegisub/ass-format-tests.ass");
    let out = dir.path().join("o.ass");
    for (args, why) in [
        (&["replace", "--find", "", "--replace", "x"][..], "--find"),
        (&["resample", "--to", "0x720"], "above zero"),
        (
            &["resample", "--to", "1280x720", "--from", "0x0"],
            "above zero",
        ),
    ] {
        let (ok, _, err) = run(fsed().args(args).arg(&src).arg("-o").arg(&out));
        assert!(!ok && err.contains(why), "{args:?}: {err}");
        assert!(!out.exists(), "{args:?}");
    }
}

/// `fsed lines x.ass | head`: a reader that stops early is no failure.
#[test]
fn closed_pipe_is_quiet() {
    use std::io::Read;
    use std::process::Stdio;
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("long.ass");
    let mut text = String::from("[Script Info]\nScriptType: v4.00+\n\n[Events]\n");
    text += "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";
    for i in 0..20_000 {
        text += &format!("Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,line {i}\n");
    }
    std::fs::write(&src, text).unwrap();
    let keep = ["filter", "--text", "line 1"];
    for args in [&["lines"][..], &keep] {
        let mut child = fsed()
            .args(args)
            .arg(&src)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // a few bytes read, then the pipe closed
        let mut out = child.stdout.take().unwrap();
        out.read_exact(&mut [0; 8]).unwrap();
        drop(out);
        let end = child.wait_with_output().unwrap();
        let err = String::from_utf8_lossy(&end.stderr);
        assert!(end.status.success(), "{args:?}: {err}");
        assert!(!err.contains("panicked"), "{args:?}: {err}");
    }
}
