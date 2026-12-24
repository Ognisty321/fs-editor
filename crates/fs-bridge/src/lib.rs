//! The narrow cxx interface the Qt GUI uses: opaque Rust types for a tab's
//! document (`Session`), video and subtitle rendering, audio and automation,
//! plus plain DTO structs. All editing logic stays in the Rust core.

mod automation;
mod free;
mod kanji;
mod media;
mod session;
mod spell;
mod split;
mod track;
mod visual;

use automation::{AutoloadJob, run_script_job};
pub use automation::{Automation, ScriptJob};
use fs_core::tags::{set_cps_ignore, set_wraps_ignore};
pub use kanji::KanjiTimer;
use kanji::new_kanji_timer;
pub use media::{Audio, Renderer, Video};
pub use session::{Backup, EmbeddedSubs, FontUses, RenderSubs, Session};
use session::{collect_fonts, parse_style_lines, style_lines, style_with_changes, syllables_of};
pub use spell::{Speller, Thesaurus};
use spell::{new_speller, new_thesaurus, text_words, thesaurus_word};

// the export functions mirror Aegisub's Export dialog options one to one
#[allow(clippy::too_many_arguments)]
#[cxx::bridge(namespace = "fsb")]
pub mod ffi {
    /// One grid row (in translation mode: an original/translation pair).
    #[derive(Debug, Clone, Default)]
    struct Row {
        start: i64,
        end: i64,
        layer: i32,
        style: String,
        actor: String,
        effect: String,
        margin_l: i32,
        margin_r: i32,
        margin_v: i32,
        /// Text, or the translation in TL mode.
        text: String,
        /// TL mode: the original (foreign) text.
        original: String,
        comment: bool,
        /// TL mode: "not confirmed" marker.
        doubtful: bool,
        /// TL mode: the row has a translation event.
        translated: bool,
        cps: f64,
        /// Characters per visual line, e.g. `38/12`.
        wraps: String,
        /// 0 = as loaded, 1 = modified, 2 = modified and saved.
        state: u8,
        /// Kainote actor-field prefixes (`[bookmark]` …), hidden from Actor.
        markers: String,
    }

    /// What the grid needs to size its columns, without fetching every row.
    #[derive(Debug, Clone, Default)]
    struct ColumnInfo {
        /// Characters of the longest layer number, 0 when every layer is 0.
        layer_len: usize,
        /// Digits of the hours of the latest time, at least 1.
        hour_len: usize,
        any_margin_l: bool,
        any_margin_r: bool,
        any_margin_v: bool,
        /// Distinct values; actors and effects without the empty one.
        styles: Vec<String>,
        actors: Vec<String>,
        effects: Vec<String>,
    }

    #[derive(Debug, Clone, Default)]
    struct FileInfo {
        path: String,
        /// `ASS`, `SRT`, …
        format: String,
        encoding: String,
        tl_mode: bool,
        modified: bool,
        play_res_x: i32,
        play_res_y: i32,
        /// `[Script Info]` keys Kainote stores for the session.
        video_file: String,
        audio_file: String,
        keyframes_file: String,
    }

    /// A line of a file that did not read as it should: 0 a second section with the header `what`,
    /// 1 not a `Key: value` line, 2 of the unknown kind `what` (these stay in the file, unused),
    /// 3 a style and 4 an event with fewer fields than Format.
    #[derive(Debug, Clone, PartialEq)]
    struct LoadProblem {
        line: usize,
        kind: u8,
        what: String,
    }

    #[derive(Debug, Clone, PartialEq)]
    struct LoadProblems {
        count: usize,
        first: Vec<LoadProblem>,
    }

    /// Kainote's conversion settings. To ASS from another format: the resolution (when both are
    /// above 0), a `Style:` line taking Default's place and tags put before each line. New end
    /// times: `ms_per_char` per character without tags, at least a second, cut at the next start;
    /// a TMP file (no end times) always gets them.
    #[derive(Debug, Clone, Default)]
    struct ConvertSpec {
        res_x: i32,
        res_y: i32,
        style: String,
        tags: String,
        new_ends: bool,
        ms_per_char: i32,
    }

    #[derive(Debug, Clone, Default, PartialEq)]
    struct StyleData {
        name: String,
        font: String,
        size: f64,
        /// `&HAABBGGRR` strings as in the file.
        primary: String,
        secondary: String,
        outline_color: String,
        back: String,
        bold: bool,
        italic: bool,
        underline: bool,
        strikeout: bool,
        scale_x: f64,
        scale_y: f64,
        spacing: f64,
        angle: f64,
        border_style: i32,
        outline: f64,
        shadow: f64,
        alignment: i32,
        margin_l: i32,
        margin_r: i32,
        margin_v: i32,
        encoding: i32,
    }

    /// Aegisub's Export: its dialog's options and what the chosen format asks for.
    #[derive(Debug, Clone, Default)]
    struct ExportSpec {
        /// Lines with a style missing from the file get Default.
        fix_styles: bool,
        /// "Transform framerate" from/to ("video": the video's timecodes); empty `fps_to` skips it.
        fps_from: String,
        fps_to: String,
        /// Text encoding label (`UTF-8`, `windows-1250`, …).
        encoding: String,
        /// Encore and TranStation: the rate of their SMPTE times, "video" or `num/den`.
        smpte_fps: String,
        /// SMPTE drop-frame timecodes (29.97).
        smpte_drop: bool,
        /// EBU STL settings, numbered as Aegisub's dialog (fs_formats::export::EbuSettings).
        ebu_tv_standard: u8,
        ebu_text_encoding: u8,
        ebu_max_line_length: i32,
        ebu_line_wrapping: u8,
        ebu_translate_alignments: bool,
        /// `hh:mm:ss:ff`.
        ebu_timecode_offset: String,
        ebu_inclusive_end_times: bool,
        ebu_display_standard: u8,
    }

    /// Aegisub's "Resample Resolution" settings.
    #[derive(Debug, Clone, Default)]
    struct ResampleSpec {
        from_x: i32,
        from_y: i32,
        to_x: i32,
        to_y: i32,
        /// Added to the source in the manual aspect ratio mode.
        margin_l: i32,
        margin_r: i32,
        margin_t: i32,
        margin_b: i32,
        /// 0 stretch, 1 add borders, 2 remove borders, 3 manual.
        ar_mode: u8,
        /// "YCbCr Matrix" values to convert colours between; empty = keep them.
        from_matrix: String,
        to_matrix: String,
    }

    /// The Shift Times panel's settings.
    #[derive(Debug, Clone, Default)]
    struct ShiftSpec {
        /// Offset in ms (or frames when `frames`); sign gives the direction.
        amount: i64,
        frames: bool,
        /// 0 both, 1 start, 2 end.
        which: u8,
        /// 0 all, 1 selected, 2 from first selected, 3 start >= active,
        /// 4 start <= active, 5 by styles.
        lines: u8,
        selected: Vec<usize>,
        active: usize,
        styles: Vec<String>,
        /// Also shift `\move`, `\t`, `\fad`-style tag times (relative to line start).
        tag_times: bool,
        /// 0 leave, 1 fix overlaps, 2 new end times from text length.
        end_fix: u8,
    }

    #[derive(Debug, Clone, Default)]
    struct FilterSpec {
        hide_styles: Vec<String>,
        hide_rows: Vec<usize>,
        hide_comments: bool,
        only_doubtful: bool,
        only_untranslated: bool,
        invert: bool,
    }

    #[derive(Debug, Clone, Default)]
    struct FindSpec {
        pattern: String,
        replacement: String,
        regex: bool,
        match_case: bool,
        skip_tags: bool,
        /// Only inside `{...}` blocks (Kainote's "Skip text").
        skip_text: bool,
        /// 0 text, 1 style, 2 actor, 3 effect.
        field: u8,
        include_comments: bool,
        /// Restrict to these rows (empty = all).
        rows: Vec<usize>,
        /// Only at the start / the end of the field (Kainote).
        at_start: bool,
        at_end: bool,
        /// A multireplacer rule's case of the replacement: 1 that of the match, 2 as written,
        /// 3 lower, 4 upper case; 0 that of the match when ignoring case, else as written.
        case_rule: u8,
    }

    /// One match of Find all (Kainote's results list): where it is, as [`FindHit`], and
    /// what the list shows of the field it is in.
    #[derive(Debug, Clone, Default, PartialEq)]
    struct FindMatch {
        row: usize,
        original: bool,
        start: usize,
        end: usize,
        /// The field as the search saw it, to tell whether it changed since.
        line: u64,
        /// The field, or of a long one the part around the match, and where the match is in it.
        shown: String,
        shown_start: usize,
        shown_end: usize,
    }

    /// A match Find next shows: in row `row` (-1: none), in a translation row's original or in
    /// the line's field, at UTF-16 `start..end` of it.
    #[derive(Debug, Clone, Default, PartialEq)]
    struct FindHit {
        row: i64,
        original: bool,
        start: usize,
        end: usize,
    }

    #[derive(Debug, Clone, Default)]
    struct PostSpec {
        lead_in: i64,
        lead_out: i64,
        /// Gaps up to `adjacent` close at `bias` (0 previous end .. 1 next start).
        adjacent: i64,
        bias: f64,
        /// Overlaps up to this close too (Aegisub's "Max overlap").
        overlap: i64,
        kf_before_start: i64,
        kf_after_start: i64,
        kf_before_end: i64,
        kf_after_end: i64,
        snap_keyframes: bool,
        rows: Vec<usize>,
    }

    /// What the visual tools edit on a line, in script coordinates.
    #[derive(Debug, Clone, Default)]
    struct Visual {
        /// `\an` (or the style's alignment).
        align: i32,
        /// Position: `\pos`, the `\move` start, or derived from alignment/margins.
        x: f64,
        y: f64,
        has_pos: bool,
        has_move: bool,
        x2: f64,
        y2: f64,
        t1: i64,
        t2: i64,
        has_org: bool,
        org_x: f64,
        org_y: f64,
        /// 0 none, 1 rectangle, 2 vector.
        clip: u8,
        inverse: bool,
        clip_x1: f64,
        clip_y1: f64,
        clip_x2: f64,
        clip_y2: f64,
        /// Vector clip drawing (with its scale), `m 0 0 l …`.
        clip_drawing: String,
        clip_scale: i32,
        /// `\p` drawing in the text, if the line is a drawing.
        drawing: String,
        drawing_scale: i32,
        fscx: f64,
        fscy: f64,
        frz: f64,
        frx: f64,
        fry: f64,
        /// `\fax`, `\fay`.
        fax: f64,
        fay: f64,
        /// The script's PlayResY, for the camera's distance.
        play_res_y: f64,
    }

    /// Compared lines whose texts differ, with the differing parts of each text as
    /// (start, length) pairs in UTF-16 units.
    #[derive(Debug, Clone, Default)]
    struct ComparePair {
        row: usize,
        other: usize,
        spans: Vec<usize>,
        other_spans: Vec<usize>,
    }

    /// A row's times without its text: cheap to fetch for every row.
    #[derive(Debug, Clone, Default)]
    struct RowSpan {
        start: i64,
        end: i64,
        comment: bool,
    }

    #[derive(Debug, Clone, Default)]
    struct Syllable {
        start: i64,
        end: i64,
        text: String,
    }

    /// The kanji timer's line pair: matched groups, the current selection and the rest.
    struct KanjiState {
        group_src: Vec<String>,
        group_dst: Vec<String>,
        sel_src: Vec<String>,
        rest_src: Vec<String>,
        sel_dst: String,
        rest_dst: String,
        remaining_src: usize,
        remaining_dst: usize,
    }

    /// A font or graphic embedded in the script.
    struct AttachmentRow {
        font: bool,
        name: String,
        size: usize,
    }

    /// A chapter of a media file.
    struct Chapter {
        start: i64,
        title: String,
    }

    /// One meaning in a thesaurus: `(part of speech) word`, and further synonyms.
    struct ThesEntry {
        meaning: String,
        synonyms: Vec<String>,
    }

    /// A text subtitle stream inside a media file.
    struct SubTrack {
        index: i32,
        codec: String,
        language: String,
        title: String,
    }

    #[derive(Debug, Clone, Default)]
    struct VideoInfo {
        width: i32,
        height: i32,
        frames: i64,
        fps: f64,
        vfr: bool,
        sar_num: i32,
        sar_den: i32,
        duration_ms: i64,
        /// The file's own YCbCr Matrix ("TV.709"); empty when untagged.
        matrix: String,
        /// No colour matrix in the file: it is guessed by size (Aegisub warns).
        untagged: bool,
        /// HDR or wide gamut colours, which subtitles cannot match (Aegisub warns).
        hdr: bool,
        /// The YCbCr Matrix a script on this video should have (Aegisub's best practice).
        best_matrix: String,
    }

    /// A frame's planes as its decoder gives them, for the video view's shader to make RGB of
    /// (`fs_media::PlaneLayout`).
    #[derive(Debug, Clone, Copy, Default)]
    struct FramePlanes {
        /// False for a frame without such planes (a packed, RGB or interlaced one): `frame` is
        /// the way then.
        planar: bool,
        /// False when a buffer was too small for its plane and nothing was copied; the sizes
        /// below say what they need.
        copied: bool,
        width: i32,
        height: i32,
        chroma_width: i32,
        chroma_height: i32,
        /// Of a sample: 1, or 2 (16 bits, native-endian).
        bytes: i32,
        /// R, G and B in 0..1 (to be clamped), each the sum of its four factors times Y, U, V
        /// and 1, with a sample as 0..1 of the bits it is stored in: the matrix and range of
        /// the script's header, as `frame` converts with.
        to_rgb: [f32; 12],
        /// Where the first chroma sample lies, in luma samples from the first luma sample.
        chroma_x: f32,
        chroma_y: f32,
        /// The most a chroma value interpolated along a row can be, as a sample is 0..1.
        chroma_top: f32,
    }

    #[derive(Debug, Clone, Default)]
    struct MacroItem {
        id: usize,
        script: String,
        name: String,
        /// What Aegisub's hotkey.json calls it.
        command: String,
        description: String,
    }

    /// What the Automation menu shows for a macro (Aegisub's validate and is_active).
    #[derive(Debug, Clone, Default)]
    struct MacroState {
        /// Its script serves this file (autoloaded or listed by it).
        visible: bool,
        enabled: bool,
        /// It has an is_active function: drawn as a check item.
        toggle: bool,
        checked: bool,
        /// validate's replacement for the description; empty keeps it.
        help: String,
    }

    /// An entry of the export dialog's filter list (Aegisub's): the built-in filters among the
    /// scripts' by priority.
    #[derive(Debug, Clone, Default)]
    struct FilterItem {
        /// Unique: a script filter named like one before it gets " (1)", " (2)", ….
        name: String,
        description: String,
        /// 0 a script's filter, 1 Transform Framerate, 2 Fix Styles.
        kind: u8,
        /// A script filter with a config function: its settings panel.
        config: bool,
    }

    /// A script the file's "Automation Scripts" lists that is not loaded yet (Aegisub's local
    /// scripts).
    #[derive(Debug, Clone, Default)]
    struct LocalScript {
        /// As the file has it, location specifier first.
        token: String,
        /// Empty for an unknown location specifier.
        path: String,
        /// The folder `path` is relative to.
        base: String,
        exists: bool,
    }

    /// A loaded automation script, for the Automation Manager.
    #[derive(Debug, Clone, Default)]
    struct ScriptItem {
        path: String,
        name: String,
        description: String,
        author: String,
        version: String,
        /// Load error; empty when it loaded.
        error: String,
        /// Found in an autoload dir (reloading brings it back, so it is not removable).
        autoload: bool,
        /// It serves the file asked about: autoloaded or listed by it.
        shown: bool,
        macros: usize,
        filters: usize,
    }

    /// The editor state handed to the C++ side after a macro ran.
    #[derive(Debug, Clone, Default)]
    struct MacroResult {
        changed: bool,
        selection: Vec<usize>,
        active: i64,
        /// The script moved the edit box cursor (`aegisub.gui`): positions as in `MacroContext`.
        edit_changed: bool,
        cursor: i64,
        sel_start: i64,
        sel_end: i64,
    }

    /// The editor around a macro run: `aegisub.get_audio_selection` and `aegisub.gui` read it.
    #[derive(Debug, Clone, Default)]
    struct MacroContext {
        /// Audio is open: its selection in ms.
        has_audio: bool,
        audio_start: i64,
        audio_end: i64,
        /// Edit box cursor and selection: 1-based UTF-8 byte positions, as Aegisub's Scintilla.
        cursor: i64,
        sel_start: i64,
        sel_end: i64,
        /// The window as it is now, for `aegisub.project_properties` (Aegisub keeps these
        /// current; the file has them as of its last save): the grid's first row, the video
        /// frame and the video's zoom (1 = its own size).
        scroll_position: i64,
        video_position: i64,
        video_zoom: f64,
    }

    /// One `aegisub.dialog.display` control; `kind` of the value:
    /// 0 none, 1 text, 2 int, 3 float, 4 bool, 5 colour (`#RRGGBB[AA]` in `text`).
    #[derive(Debug, Clone, Default)]
    struct DialogControlData {
        class_name: String,
        name: String,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        hint: String,
        label: String,
        kind: u8,
        text: String,
        num: f64,
        flag: bool,
        items: Vec<String>,
        has_min: bool,
        min: f64,
        has_max: bool,
        max: f64,
        step: f64,
    }

    #[derive(Debug, Clone, Default)]
    struct DialogData {
        title: String,
        controls: Vec<DialogControlData>,
        /// Button labels; empty = OK and Cancel.
        buttons: Vec<String>,
        /// Ids parallel to `buttons` (`ok`, `cancel`, … or empty).
        button_ids: Vec<String>,
    }

    #[derive(Debug, Clone, Default)]
    struct DialogReply {
        /// False when closed or a `cancel` button was pressed.
        accepted: bool,
        /// Pressed button label (empty for the default OK).
        button: String,
        /// `controls` with the edited values, same order.
        controls: Vec<DialogControlData>,
    }

    unsafe extern "C++" {
        include!("fs-bridge/include/host.h");
        type AutomationHost;
        fn dialog(self: &AutomationHost, d: &DialogData) -> DialogReply;
        fn open_files(
            self: &AutomationHost,
            title: &str,
            dir: &str,
            file: &str,
            wildcard: &str,
            multiple: bool,
            must_exist: bool,
        ) -> Vec<String>;
        fn save_file(
            self: &AutomationHost,
            title: &str,
            dir: &str,
            file: &str,
            wildcard: &str,
            dont_prompt_overwrite: bool,
        ) -> String;
        fn progress(self: &AutomationHost, percent: f64);
        fn task(self: &AutomationHost, text: &str);
        fn title(self: &AutomationHost, text: &str);
        fn is_cancelled(self: &AutomationHost) -> bool;
        fn status_text(self: &AutomationHost, text: &str);
        fn log(self: &AutomationHost, text: &str);
        /// Empty when the clipboard holds no text.
        fn clipboard_get(self: &AutomationHost) -> String;
        fn clipboard_set(self: &AutomationHost, text: &str) -> bool;

        type PanicHandler;
        fn fatal(self: &PanicHandler, message: &str);

        type Progress;
        fn report(self: &Progress, done: i64, total: i64) -> bool;
    }

    extern "Rust" {
        /// Call once from the GUI thread: a panic there reaches the bridge, which aborts
        /// the process, so `handler` gets the message first to save the open work.
        fn install_panic_hook(handler: UniquePtr<PanicHandler>);

        type Session;
        type FontUses;
        /// Another script's faces too (all open tabs).
        fn add(self: &mut FontUses, other: &FontUses);
        /// Font collector report (one line per face). Fonts attached to `media` are searched
        /// too; a non-empty `dest` receives a copy of every found file. Safe off the GUI thread.
        fn collect_fonts(
            uses: &FontUses,
            dirs: Vec<String>,
            media: &str,
            dest: &str,
        ) -> Result<String>;
        fn new_session() -> Box<Session>;
        fn open(self: &mut Session, path: &str) -> Result<()>;
        /// `encoding`: an encoding label (Aegisub's "Open with charset"); the rest are
        /// Aegisub's plain text import options.
        fn open_as(
            self: &mut Session,
            path: &str,
            encoding: &str,
            actor_separator: &str,
            comment_starter: &str,
            include_blank: bool,
        ) -> Result<()>;
        /// The stream `read_embedded` took out of `video`, as an unsaved ASS script.
        fn open_embedded_subs(self: &mut Session, subs: &EmbeddedSubs);
        fn save(self: &mut Session, path: &str) -> Result<()>;
        /// Whether the format a save to `path` writes (its extension's, for a new name) holds
        /// all of the subtitles; Save asks for an ASS name if not.
        fn lossless(self: &Session, path: &str) -> bool;
        /// A copy of the subtitles through the export steps, in the format of `path`'s name
        /// (`.ttxt`, `.encore.txt`, `.transtation.txt`, `.stl` included); the open file stays.
        fn export_copy(self: &Session, path: &str, spec: &ExportSpec, video: &[i64]) -> Result<()>;
        fn save_translation(self: &Session, path: &str) -> Result<()>;
        fn autosave(self: &Session, path: &str) -> Result<()>;
        /// The subtitles as they are now (O(1)), for `Backup::write` on another thread.
        fn backup(self: &Session) -> Box<Backup>;
        type Backup;
        /// Write the copy as ASS (Aegisub's `.AUTOSAVE.ass`).
        fn write(self: &Backup, path: &str) -> Result<()>;
        fn convert(self: &mut Session, format: &str) -> Result<()>;
        fn convert_with(self: &mut Session, format: &str, spec: &ConvertSpec) -> Result<()>;
        /// Kainote's conversion FPS for files in frames without their own rate or a video's (0: 23.976).
        fn set_default_fps(self: &mut Session, fps: f64);
        /// Whether the format was converted since the file was read or saved: Save asks for a name.
        fn converted(self: &Session) -> bool;
        /// Forget the file (a recovered autosave): Save asks for a name, modified until then.
        fn detach(self: &mut Session);
        /// A new line before (after) `row` in its style; `fit` cuts the times to the free time.
        fn insert_beside(
            self: &mut Session,
            row: usize,
            after: bool,
            start: i64,
            end: i64,
            fit: bool,
        ) -> usize;
        /// The grid's selection, kept with each undo step: undo and redo bring theirs back.
        fn set_selection(self: &mut Session, rows: &[usize], active: i64);
        fn selected_rows(self: &Session) -> Vec<usize>;
        fn selected_active(self: &Session) -> i64;
        fn file_info(self: &Session) -> FileInfo;
        fn load_problems(self: &Session, max: usize) -> LoadProblems;
        /// Edits with the same non-empty `amend` make one undo step.
        fn set_info_value(self: &mut Session, key: &str, value: &str, amend: &str);
        fn set_project_value(self: &mut Session, key: &str, value: &str);
        fn set_info_quietly(self: &mut Session, key: &str, value: &str);
        fn project_value(self: &Session, key: &str) -> String;
        fn info_value(self: &Session, key: &str) -> String;
        fn generation(self: &Session) -> u64;

        fn row_count(self: &Session) -> usize;
        fn row_spans(self: &Session) -> Vec<RowSpan>;
        /// Those of `rows`, one for each (zeros for a row that is not there).
        fn spans_of(self: &Session, rows: &[usize]) -> Vec<RowSpan>;
        /// The rows whose line has one of the styles.
        fn rows_with_styles(self: &Session, styles: &[String]) -> Vec<usize>;
        fn column_info(self: &mut Session) -> ColumnInfo;
        /// Kainote's subtitle comparison of `rows` with `other_rows` of `other`.
        fn compare(
            self: &Session,
            other: &Session,
            rows: &[usize],
            other_rows: &[usize],
            by_times: bool,
            by_styles: bool,
        ) -> Vec<ComparePair>;
        fn row(self: &Session, i: usize) -> Row;
        fn set_row(self: &mut Session, i: usize, row: &Row, amend: &str);
        fn set_rows_field(self: &mut Session, rows: &[usize], field: &str, value: &str);
        /// `field` of each row set to its value; the same non-empty `amend` makes one undo step.
        fn set_rows_values(
            self: &mut Session,
            rows: &[usize],
            field: &str,
            values: &[String],
            amend: &str,
        );
        /// New texts for rows, as one undo step.
        fn set_texts(self: &mut Session, rows: &[usize], texts: &[String], description: &str);
        fn insert_row(self: &mut Session, at: usize, start: i64, end: i64) -> usize;
        fn duplicate_rows(self: &mut Session, rows: &[usize]) -> Vec<usize>;
        fn delete_rows(self: &mut Session, rows: &[usize]);
        fn clear_text(self: &mut Session, rows: &[usize]);
        fn clear_text_keep_tags(self: &mut Session, rows: &[usize]);
        /// Kainote's trees: the rows closed trees fold away.
        fn tree_hidden(self: &Session) -> Vec<usize>;
        /// The rows' lasting ids, which edits that move lines do not change.
        fn row_ids(self: &Session, rows: &[usize]) -> Vec<u64>;
        /// The rows, in order, that hold any of `ids`.
        fn rows_of_ids(self: &Session, ids: &[u64]) -> Vec<usize>;
        /// The rows of the tree `row` describes (empty when it describes none).
        fn tree_members(self: &Session, row: usize) -> Vec<usize>;
        /// A closed tree for each run of the rows, its description line holding `description`;
        /// returns the description rows.
        fn make_tree(self: &mut Session, rows: &[usize], description: &str) -> Vec<usize>;
        /// The rows in no tree join the tree `head` describes; the head's new row, -1 if none joined.
        fn tree_add_lines(self: &mut Session, head: usize, rows: &[usize]) -> i64;
        fn toggle_tree(self: &mut Session, row: usize);
        fn remove_tree(self: &mut Session, row: usize);
        fn join_rows(self: &mut Session, rows: &[usize], mode: u8) -> i64;
        fn recombine_rows(self: &mut Session, rows: &[usize]) -> Vec<usize>;
        fn change_fps(self: &mut Session, from: &str, to: &str, video: &[i64]) -> Result<()>;
        fn stretch_times(self: &mut Session, anchor: i64, from: i64, to: i64);
        fn split_by_karaoke(self: &mut Session, rows: &[usize]) -> Vec<usize>;
        /// `at_ms`: -1 estimates the split time from the text lengths, -2 keeps both parts' times.
        /// `original`: `byte_pos` is in a translator pair's original (the other half stays whole).
        fn split_row(
            self: &mut Session,
            row: usize,
            byte_pos: usize,
            at_ms: i64,
            original: bool,
        ) -> i64;
        fn swap_rows(self: &mut Session, a: usize, b: usize);
        /// Replace each row by one copy per part (split into words, wraps, frames…): `rows[i]`
        /// takes the next `counts[i]` parts. One undo step; returns the new rows.
        fn explode_rows(
            self: &mut Session,
            rows: &[usize],
            counts: &[usize],
            texts: &[String],
            starts: &[i64],
            ends: &[i64],
        ) -> Vec<usize>;
        fn move_rows(self: &mut Session, rows: &[usize], delta: i64) -> Vec<usize>;
        /// Kainote's split of the row's `text` into characters (2), words (3) or wraps (4) keeping each
        /// piece where it was (its own `\an`, `\pos` or `\move`); empty when there is nothing to split.
        fn split_positioned(self: &Session, row: usize, text: &str, how: u8) -> Vec<String>;
        /// The row's `text` for each of `times` (ms), its `\move` as the `\pos` it is at then.
        fn frame_texts(self: &Session, row: usize, text: &str, times: &[i64]) -> Vec<String>;
        fn make_continuous(self: &mut Session, rows: &[usize], next: bool);
        fn sort_rows(self: &mut Session, key: u8, selected_only: bool, rows: &[usize]);
        fn shift(self: &mut Session, spec: &ShiftSpec, fps_timecodes: &[i64]) -> usize;
        /// Aegisub's Snap start (end) to video: the rows start (end) at the frame, `start..end`,
        /// and an end before it (a start after it) moves to it too.
        fn snap_to_video(self: &mut Session, rows: &[usize], start: i64, end: i64, set_start: bool);
        fn post_process(self: &mut Session, spec: &PostSpec, keyframes: &[i64], timecodes: &[i64]);
        fn spec_rows(
            self: &Session,
            lines: u8,
            selected: &[usize],
            active: usize,
            styles: &[String],
        ) -> Vec<usize>;
        fn filter(self: &Session, spec: &FilterSpec) -> Vec<usize>;
        /// Aegisub's Find next, from UTF-16 `pos` of row `row`'s field (`original`: in a
        /// translation row's original, which comes first).
        fn find_next(
            self: &Session,
            spec: &FindSpec,
            row: usize,
            original: bool,
            pos: usize,
        ) -> Result<FindHit>;
        /// Replace next: the match `hit` shows, if still there; the UTF-16 end of what replaced
        /// it, or -1.
        fn replace_hit(self: &mut Session, spec: &FindSpec, hit: &FindHit) -> Result<i64>;
        /// Every matching row, in order (Kainote's Find all).
        fn find_all(self: &Session, spec: &FindSpec) -> Result<Vec<usize>>;
        /// Every match, in order, up to `max` of them.
        fn find_matches(self: &Session, spec: &FindSpec, max: usize) -> Result<Vec<FindMatch>>;
        fn replace_all(self: &mut Session, spec: &FindSpec) -> Result<usize>;
        /// Kainote's Replace in the search results: the matches ticked (of `find_matches`), in
        /// one undo step; a field changed since the search is left. How many were replaced.
        fn replace_matches(
            self: &mut Session,
            spec: &FindSpec,
            matches: &[FindMatch],
        ) -> Result<usize>;
        fn replace_rules(self: &mut Session, specs: &[FindSpec]) -> Result<usize>;
        /// Kainote's multireplacer results: `matches[i]` ticked, replaced by `specs[rules[i]]`.
        fn replace_rule_matches(
            self: &mut Session,
            specs: &[FindSpec],
            matches: &[FindMatch],
            rules: &[usize],
        ) -> Result<usize>;
        fn overlapping(self: &Session, row: usize) -> Vec<usize>;
        fn rows_at(self: &Session, ms: i64) -> Vec<usize>;
        /// Kainote's line for a time: one showing then, else the nearest start; -1 for none.
        fn row_near(self: &Session, ms: i64) -> i64;
        fn resample(self: &mut Session, spec: &ResampleSpec);
        /// The fonts and characters the script uses, for [`collect_fonts`] on another thread.
        fn font_uses(self: &Session) -> Box<FontUses>;
        fn copy_rows(self: &Session, rows: &[usize]) -> String;
        fn paste_rows(self: &mut Session, at: usize, text: &str) -> Vec<usize>;
        fn paste_over(self: &mut Session, rows: &[usize], text: &str, fields: u16) -> Vec<usize>;

        fn undo(self: &mut Session) -> bool;
        fn redo(self: &mut Session) -> bool;
        fn can_undo(self: &Session) -> bool;
        /// Aegisub's undo levels (at least 2), kept for files opened in this session later.
        fn set_undo_limit(self: &mut Session, steps: usize);
        fn can_redo(self: &Session) -> bool;
        fn history(self: &Session) -> Vec<String>;
        /// The step Undo (Redo) would take back (do again); empty when there is none.
        fn undo_description(self: &Session) -> String;
        fn redo_description(self: &Session) -> String;
        fn undo_to(self: &mut Session, steps: usize);
        /// The lines as last saved, undone or redone to; false when they are not in the history.
        fn undo_to_saved(self: &mut Session) -> bool;

        fn styles(self: &Session) -> Vec<StyleData>;
        fn attachments(self: &Session) -> Vec<AttachmentRow>;
        /// Embed a file into [Fonts] or [Graphics]; returns the stored name.
        fn attach_file(self: &mut Session, font: bool, path: &str) -> Result<String>;
        /// Font files into [Fonts], one undo step, skipping ones already attached; how many went in.
        fn attach_fonts(self: &mut Session, paths: &[String]) -> Result<usize>;
        fn extract_attachment(self: &Session, font: bool, name: &str, path: &str) -> Result<()>;
        fn remove_attachment(self: &mut Session, font: bool, name: &str);
        /// An attachment's decoded bytes; empty when there is none.
        fn attachment_data(self: &Session, font: bool, name: &str) -> Vec<u8>;
        /// The file name an attachment extracts to (without SSA's `_0`).
        fn attachment_file_name(name: &str) -> String;
        /// The styles of a catalog file (Aegisub's and Kainote's .sty): its `Style:` lines.
        fn parse_style_lines(text: &str) -> Vec<StyleData>;
        /// `styles` as `Style:` lines, one per line, as a catalog file holds them.
        fn style_lines(styles: &[StyleData]) -> String;
        /// Kainote's editing of several styles: what changed from `before` to `after` (not the
        /// name), set on `target`; `change_styles` does it to the file's styles at `indices` in
        /// one undo step and returns how many changed.
        fn style_with_changes(
            before: &StyleData,
            after: &StyleData,
            target: &StyleData,
        ) -> StyleData;
        fn change_styles(
            self: &mut Session,
            before: &StyleData,
            after: &StyleData,
            indices: &[usize],
        ) -> usize;
        /// `index` < 0 adds it; a rename moves the lines to the new name when `rename_lines`.
        fn set_style(self: &mut Session, index: i64, style: &StyleData, rename_lines: bool);
        /// Whether lines, their `\r` tags or the translation pairing use the style: a rename asks
        /// about them only then (Aegisub's StyleRenamer).
        fn style_in_use(self: &Session, name: &str) -> bool;
        /// One undo step for them all.
        fn delete_styles(self: &mut Session, indices: &[usize]);
        fn clean_styles(self: &mut Session) -> Vec<String>;
        /// `order` lists the old style indices in their new order.
        fn reorder_styles(self: &mut Session, order: &[usize]);
        /// Add the styles, replacing ones with the same name, in one undo step.
        fn add_styles(self: &mut Session, styles: &[StyleData]);
        fn start_with_styles(self: &mut Session, styles: &[StyleData]);
        /// The subtitles for `Renderer::load_subs`, taken in O(1): `at_ms >= 0` keeps only the
        /// lines shown then (Aegisub's after an edit).
        fn render_subs(self: &Session, hide_original: bool, at_ms: i64) -> Box<RenderSubs>;

        fn tl_enable(self: &mut Session, on: bool);
        fn set_doubtful(self: &mut Session, rows: &[usize], on: bool);
        fn next_doubtful(self: &Session, from: usize) -> i64;
        fn next_untranslated(self: &Session, from: usize) -> i64;
        fn paste_translation(self: &mut Session, first: usize, text: &str) -> usize;
        /// Kainote's translation matching: `op` 0 delete, 1 insert, 2 join the translation;
        /// 3 delete, 4 insert, 5 join the original (`tlmode::Shift` order).
        fn tl_shift_rows(self: &mut Session, rows: &[usize], op: u8);

        fn visual(self: &Session, row: usize) -> Visual;
        fn set_tags(self: &mut Session, rows: &[usize], tags: &str, amend: &str);
        /// `tags[i]` into `rows[i]`, one edit.
        fn set_each_tags(self: &mut Session, rows: &[usize], tags: &[String], amend: &str);
        /// `tags`: comma-separated, each changed by its own of `deltas`, one after another.
        fn adjust_tag(
            self: &mut Session,
            rows: &[usize],
            base: &[String],
            tags: &str,
            mode: u8,
            deltas: &[f64],
            amend: &str,
        );
        /// Kainote's all-tags tool (Hydra): `tag` in the rows rewritten from `base`, their texts
        /// as the drag began. `values`: the sliders now, `from`: where they began (the active
        /// row's values). `mode`: 0 add, 1 set everywhere, 2 multiply by the line's number (its
        /// own value + n·Δ), 3/4 gradient over the text up/down, 5/6 over the lines up/down,
        /// 7 insert (in the active row at its bytes `sel_from..sel_to`, each other row and a
        /// negative `sel_from` at the line's start), 8 step from the active row (its value + n·Δ).
        #[allow(clippy::too_many_arguments)]
        fn hydra(
            self: &mut Session,
            rows: &[usize],
            active: usize,
            base: &[String],
            tag: &str,
            mode: u8,
            values: &[f64],
            from: &[f64],
            sel_from: i64,
            sel_to: i64,
            amend: &str,
        );
        /// The values the row starts with for the all-tags tool's sliders (the style's where it
        /// has no such tag; `\pos` where the line is); `count` for plain numbers.
        fn tag_values(self: &Session, row: usize, tag: &str, count: usize) -> Vec<f64>;
        /// Kainote's "preserve proportions": the rows' places scaled by (sx, sy), then turned by
        /// `turn` degrees (counter-clockwise on screen), around (cx, cy).
        fn transform_places(
            self: &mut Session,
            rows: &[usize],
            cx: f64,
            cy: f64,
            sx: f64,
            sy: f64,
            turn: f64,
            amend: &str,
        );
        fn remove_tags(self: &mut Session, rows: &[usize], names: &str, amend: &str);
        fn set_drawing(self: &mut Session, row: usize, drawing: &str, amend: &str);
        /// With an `amend` key (a drag), `dx` and `dy` count from the lines as the first edit
        /// of that key found them.
        fn shift_positions(
            self: &mut Session,
            rows: &[usize],
            dx: f64,
            dy: f64,
            what: u8,
            amend: &str,
        );

        fn syllables(self: &Session, row: usize) -> Vec<Syllable>;
        /// The syllables `text` would have on a line from `start` to `end`.
        fn syllables_of(text: &str, start: i64, end: i64) -> Vec<Syllable>;
        fn kara_split(self: &mut Session, row: usize, syl: usize, char_pos: usize);
        fn kara_join(self: &mut Session, row: usize, syl: usize);
        /// The karaoke tag of the line's syllables ("k", "kf", "ko"; "" without any) and setting it.
        fn kara_kind(self: &Session, row: usize) -> String;
        fn kara_set_kind(self: &mut Session, row: usize, kind: &str);
        fn kara_set_boundary(
            self: &mut Session,
            row: usize,
            index: usize,
            ms: i64,
            shift_rest: bool,
            amend: &str,
        );
        fn kara_set_times(self: &mut Session, row: usize, start: i64, end: i64, amend: &str);

        /// The open video for scripts and frame timing; `sar` is the video's own pixel aspect.
        fn set_video_context(
            self: &mut Session,
            w: i32,
            h: i32,
            sar_num: i32,
            sar_den: i32,
            timecodes: &[i64],
            keyframes: &[i64],
        );

        fn fmt_time(ms: i64) -> String;
        fn parse_time(s: &str) -> i64;
        fn strip_tags(s: &str) -> String;
        /// The text with only its override blocks, comments and drawings (Aegisub's Clear Text).
        fn without_plain_text(s: &str) -> String;
        /// The line's text to translate as UTF-16 start and length pairs: its plain text
        /// blocks, without tags, comments, drawings or blocks of only whitespace.
        fn translatable_blocks(text: &str) -> Vec<u32>;
        /// Keyframe frame numbers from an XviD/Aegisub/… keyframes file.
        fn load_keyframes(path: &str) -> Result<Vec<i64>>;
        /// Write keyframes in Aegisub's v1 format.
        fn save_keyframes(path: &str, keyframes: &[i64]) -> Result<()>;
        /// Frame timestamps from a v1/v2 timecodes file, extended to `frames + 1` entries.
        fn load_timecodes(path: &str, frames: i64) -> Result<Vec<i64>>;
        /// Write a v2 timecodes file.
        fn save_timecodes(path: &str, timecodes: &[i64]) -> Result<()>;

        type Video;
        fn open_video(path: &str, cache_dir: &str, progress: &Progress) -> Result<Box<Video>>;
        /// Empty when the file cannot be read or has no text subtitles.
        fn subtitle_tracks(path: &str) -> Vec<SubTrack>;
        type EmbeddedSubs;
        /// Subtitle stream `index` of a video file, read on the calling thread, which need not be
        /// the session's: a Matroska file's index gives the stream at once, a file without one is
        /// read whole. `progress` returning false cancels, which is an error.
        fn read_embedded(video: &str, index: i32, progress: &Progress)
        -> Result<Box<EmbeddedSubs>>;
        /// A .txt file of no subtitle format: plain text for Aegisub's text import.
        fn is_plain_text(path: &str) -> bool;
        /// By start time; empty when the file cannot be read or has none.
        fn chapters(path: &str) -> Vec<Chapter>;
        fn info(self: &Video) -> VideoInfo;
        fn frame(self: &mut Video, n: i64, out: &mut [u8]) -> Result<()>;
        /// The frame's planes, each row after row, for a shader to convert: what playback
        /// shows, where `frame` is what a saved picture is made of.
        fn frame_planes(
            self: &mut Video,
            n: i64,
            y: &mut [u8],
            u: &mut [u8],
            v: &mut [u8],
        ) -> Result<FramePlanes>;
        fn timecodes(self: &Video) -> Vec<i64>;
        fn keyframes(self: &Video) -> Vec<i64>;
        fn frame_at_ms(self: &Video, ms: i64) -> i64;
        fn ms_at_frame(self: &Video, frame: i64) -> i64;
        /// Decode with the colour space of a script's YCbCr Matrix header, as Aegisub does:
        /// the video's own for None, TV.601 (VSFilter's) when missing or invalid.
        fn set_ycbcr_header(self: &mut Video, header: &str);
        /// A YCbCr Matrix header in Aegisub's spelling, "" when missing or invalid.
        fn ycbcr_header(header: &str) -> String;

        type Renderer;
        fn new_renderer() -> Result<Box<Renderer>>;
        /// The row's line as libass draws it at `at_ms`, in script pixels around its anchor:
        /// [left, top, right, bottom] of the text with borders (no shadow), the same of the text
        /// alone, then where the anchor is at that time. Empty when nothing of it shows.
        fn line_box(self: &mut Renderer, s: &Session, row: usize, at_ms: i64) -> Vec<f64>;
        /// Kainote's position by rectangle: where the anchor goes for a line whose box around it
        /// is `line` [left, top, right, bottom] to sit in `rect` by `align` (0-based of 21:
        /// an1-9 inside, left/centre/right below, left/centre/right above, before
        /// top/middle/bottom, after top/middle/bottom).
        fn fit_anchor(line: &[f64], rect: &[f64], align: u8) -> Vec<f64>;
        /// A closed figure's points (x, y after each other) joined by Bézier curves instead of
        /// lines (Aegisub's smoothed freehand): each segment's two control points, four numbers
        /// a segment, the closing one left out; none for fewer than three points.
        fn smooth_figure(pts: &[f64]) -> Vec<f64>;
        /// libass's 3D transform of the line `v` (\frx, \fry, \frz around its \org, \fax and
        /// \fay from (`at_x`, `at_y`), a drawing's (0,0)) for a video `storage_height` high: a
        /// 3×4 projective matrix, row after row, from (x, y, z, 1) as laid out to the screen,
        /// script pixels both.
        fn line_projection(v: &Visual, at_x: f64, at_y: f64, storage_height: f64) -> Vec<f64>;
        fn load_attached_fonts(self: &mut Renderer, media_path: &str);
        type RenderSubs;
        /// Builds the script and registers the embedded fonts (the render thread's work).
        fn load_subs(self: &mut Renderer, subs: &RenderSubs) -> Result<()>;
        fn set_script(self: &mut Renderer, ass: &str) -> Result<()>;
        fn blend(
            self: &mut Renderer,
            ms: i64,
            width: usize,
            height: usize,
            video_w: usize,
            video_h: usize,
            rgba: &mut [u8],
        ) -> Result<bool>;
        /// The subtitles alone, onto a transparent premultiplied RGBA8 image.
        fn overlay(
            self: &mut Renderer,
            ms: i64,
            width: usize,
            height: usize,
            video_w: usize,
            video_h: usize,
            rgba: &mut [u8],
        ) -> Result<bool>;
        /// The same, but only the part of the frame the subtitles cover: its pixels row after
        /// row from the start of `rgba` (which must hold a whole frame), and its left, top,
        /// right and bottom in `bounds`. 0: nothing shows; 1: drawn; 2: what the call before
        /// found, nothing written (libass saw no change, no other call came between).
        #[allow(clippy::too_many_arguments)]
        fn overlay_box(
            self: &mut Renderer,
            ms: i64,
            width: usize,
            height: usize,
            video_w: usize,
            video_h: usize,
            rgba: &mut [u8],
            bounds: &mut [i32],
        ) -> Result<i32>;

        type Speller;
        fn new_speller(aff_path: &str, dic_path: &str) -> Result<Box<Speller>>;
        fn misspelled(self: &Speller, text: &str) -> Vec<usize>;
        fn check(self: &Speller, word: &str) -> bool;
        fn suggest(self: &Speller, word: &str) -> Vec<String>;
        fn add_word(self: &mut Speller, word: &str);
        /// Words as flat [start, len, ...] in UTF-16 units; tags and drawings skipped.
        fn text_words(text: &str) -> Vec<usize>;
        /// Aegisub's syntax highlighting as flat [style, len, ...], len in UTF-16 units; style is
        /// fs_core::syntax::Style's number; template_line: a karaoke template line.
        fn syntax_styles(text: &str, template_line: bool) -> Vec<u32>;
        /// Aegisub's call tip at `pos` (UTF-16 units): `[start, end, tag position]`, the
        /// parameter's range in the tip and where the tag's name starts; empty when there is none.
        fn calltip(text: &str, pos: usize, tip: &mut String) -> Vec<usize>;
        /// What characters per second leaves out (both by default).
        fn set_cps_ignore(whitespace: bool, punctuation: bool);
        /// Kainote's wraps counted without spaces and punctuation.
        fn set_wraps_ignore(ignore: bool);

        type Thesaurus;
        fn new_thesaurus(idx_path: &str, dat_path: &str) -> Result<Box<Thesaurus>>;
        fn lookup(self: &Thesaurus, word: &str) -> Vec<ThesEntry>;
        /// What a suggestion inserts: without "(noun) " before or " (note)" after the word.
        fn thesaurus_word(suggestion: &str) -> String;

        type Audio;
        /// `track`: a stream index from `audio_tracks`, -1 the first audio track.
        fn open_audio(
            path: &str,
            track: i32,
            cache_dir: &str,
            progress: &Progress,
        ) -> Result<Box<Audio>>;
        /// Kainote's external fonts folder ("" none), for renderers made after this.
        fn set_fonts_dir(dir: &str);
        /// The output device for audio opened after this ("" the default; one not found too).
        fn set_audio_device(name: &str);
        /// Kainote's audio delay in ms, for audio opened after this.
        fn set_audio_delay(ms: i64);
        /// Whether audio opened after this plays in stereo (a track of two channels or more is
        /// then kept in as much memory again) or in mono.
        fn set_audio_stereo(on: bool);
        /// How .avs and .vpy scripts are opened from now on: the VSScript library of the
        /// VapourSynth to use ("" found), and Aegisub's Avisynth options (memory limit in MB,
        /// 0 its own; versions before 2.6; forced audio sample rate, 0 none; the down-mixer,
        /// "" none).
        fn set_script_options(
            vsscript: &str,
            avs_memory_max_mb: i32,
            avs_allow_ancient: bool,
            avs_sample_rate: i32,
            avs_downmixer: &str,
        );
        /// Whether opening the file runs it: an .avs or .vpy script, which can do all its user can.
        fn is_media_script(path: &str) -> bool;
        /// Aegisub's CleanCache of the index files in `dir` on a thread of its own: the ones used
        /// longest ago go until at most `max_files` (0: any number) of `max_mb` in all are left;
        /// those of `used`, the media file just opened, count as used now.
        fn clean_index_cache(dir: &str, used: &str, max_mb: u64, max_files: usize);
        fn audio_devices() -> Vec<String>;
        /// The audio streams; empty when the file cannot be read.
        fn audio_tracks(path: &str) -> Vec<SubTrack>;
        /// The track Kainote's preferred names (";"-separated languages or title parts) pick, -1 none.
        fn preferred_track(tracks: &[SubTrack], preferred: &str) -> i32;
        /// Silent audio, or Aegisub's white noise.
        fn blank_audio(ms: i64, noise: bool) -> Box<Audio>;
        fn duration_ms(self: &Audio) -> i64;
        /// The audio is there as soon as it is open and decoded in the background: this takes in
        /// what was decoded since the last call, for `peaks` to show, and returns how much of the
        /// track is there from its start in ms (the duration once all of it is). What is not is
        /// silence.
        fn loaded_ms(self: &mut Audio) -> i64;
        fn save_clip(self: &Audio, path: &str, start_ms: i64, end_ms: i64) -> Result<()>;
        fn rate(self: &Audio) -> u32;
        /// `(min, max, avg)` per column for samples from `start` at `spp` samples per column.
        fn peaks(self: &Audio, start: f64, spp: f64, out: &mut [f32]);
        fn spectrum(
            self: &Audio,
            start: f64,
            spp: f64,
            width: usize,
            height: usize,
            log: bool,
            curve: i32,
            out: &mut [f32],
        );
        /// Aegisub's spectrum quality (0..=3) and cache memory in MiB.
        fn set_spectrum(self: &mut Audio, quality: i32, cache_mb: i32);
        fn play(self: &mut Audio, start_ms: i64, end_ms: i64) -> Result<()>;
        fn stop(self: &Audio);
        fn playing(self: &Audio) -> bool;
        /// Where the range playing stops (a marker dragged while it plays).
        fn set_end_ms(self: &Audio, end_ms: i64);
        fn position_ms(self: &Audio) -> i64;
        fn set_volume(self: &mut Audio, v: f32);

        type KanjiTimer;
        fn new_kanji_timer() -> Box<KanjiTimer>;
        fn set_lines(self: &mut KanjiTimer, session: &Session, src_row: usize, dst_row: usize);
        fn auto_match(self: &mut KanjiTimer);
        fn accept(self: &mut KanjiTimer) -> bool;
        fn undo(self: &mut KanjiTimer) -> bool;
        fn adjust(self: &mut KanjiTimer, what: u8, grow: bool) -> bool;
        fn output(self: &KanjiTimer) -> String;
        fn state(self: &KanjiTimer) -> KanjiState;

        type Automation;
        fn new_automation(data_dir: &str, user_dir: &str) -> Box<Automation>;
        /// Without a host, dialogs are answered with their defaults.
        fn set_host(self: &mut Automation, host: UniquePtr<AutomationHost>);
        fn set_cache_dir(self: &mut Automation, dir: &str);
        /// Where `?cache` points (the user directory until set): what can be made again, the
        /// scripts' compiled files (`auto4cache`) among it. For scripts loaded after this.
        fn set_cache_token(self: &mut Automation, dir: &str);
        /// Aegisub's autoload and include folders (`|`-separated, `?user`…; empty: the standard
        /// ones), for scripts loaded after this.
        fn set_search_paths(self: &mut Automation, autoload: &str, include: &str);
        /// Aegisub's Automation/Trace Level (0 fatal … 5 trace): debug.out above it is dropped.
        fn set_trace_level(self: &Automation, level: i32);
        fn scripts(self: &Automation, session: &Session) -> Vec<ScriptItem>;
        /// The scripts the file lists (canonical paths), for `keep_scripts`.
        fn listed_scripts(self: &Automation, session: &Session) -> Vec<String>;
        /// A file closed: the scripts neither autoloaded nor in `listed` (what the open files
        /// list) are unloaded, which renumbers the macros; how many.
        fn keep_scripts(self: &mut Automation, listed: &[String]) -> usize;
        /// Reload every script and load new files in the autoload dirs; returns the load errors.
        fn reload(self: &mut Automation) -> Vec<String>;
        fn load_autoload(self: &mut Automation) -> Vec<String>;
        /// Kainote's autoload in the background: started, the scripts load on a thread of their
        /// own; finished, they are waited for and added (the load errors returned).
        type AutoloadJob;
        fn start_autoload(self: &mut Automation) -> Box<AutoloadJob>;
        /// Whether they are loaded; also answers what the loading scripts ask of the GUI thread
        /// (the clipboard), so it is to be polled.
        fn autoload_done(self: &Automation, job: &AutoloadJob) -> bool;
        fn finish_autoload(self: &mut Automation, job: Box<AutoloadJob>) -> Vec<String>;
        fn load_script(self: &mut Automation, path: &str) -> Result<()>;
        /// Reload script `index` (of `scripts()`) in place.
        fn reload_script(self: &mut Automation, index: usize) -> Result<()>;
        fn remove_script(self: &mut Automation, index: usize);
        /// The scripts the file asks for that are not loaded (Aegisub's local scripts).
        fn local_scripts(self: &Automation, session: &Session) -> Vec<LocalScript>;
        /// The file lists (or no longer lists) a script added (removed) by hand.
        fn add_local_script(self: &Automation, session: &mut Session, path: &str);
        fn remove_local_script(self: &Automation, session: &mut Session, path: &str);
        fn macros(self: &Automation) -> Vec<MacroItem>;
        fn export_filters(self: &Automation, session: &Session) -> Vec<FilterItem>;
        /// The export dialog's settings panels, as a job: every script filter's config function
        /// with what the file last exported with put back.
        fn start_filter_configs(self: &Automation, session: &Session) -> Box<ScriptJob>;
        /// The panels parallel to `export_filters()` (no controls: none); an error when the
        /// user cancelled.
        fn finish_filter_configs(self: &Automation, job: Box<ScriptJob>)
        -> Result<Vec<DialogData>>;
        /// Export filters `ids` (of `export_filters()`, in the order they run) as a job: run it
        /// with `run_script_job`. `panels` as the export dialog left them; the session keeps
        /// them for the next export.
        fn start_export(
            self: &Automation,
            ids: &[usize],
            panels: &[DialogData],
            spec: &ExportSpec,
            video: &[i64],
            session: &mut Session,
        ) -> Result<Box<ScriptJob>>;
        /// Saves what the filters made; false when they were cancelled or failed (see the log).
        fn finish_export(
            self: &Automation,
            job: Box<ScriptJob>,
            session: &Session,
            path: &str,
            spec: &ExportSpec,
            video: &[i64],
        ) -> Result<bool>;
        /// Every macro's state, by id, for the Automation menu as it opens.
        fn macro_states(
            self: &Automation,
            session: &Session,
            rows: &[usize],
            active: i64,
            editor: &MacroContext,
        ) -> Vec<MacroState>;
        /// A script run in three steps (Aegisub's BackgroundScriptRunner): prepared and applied
        /// on the GUI thread, run on a worker while the host brings dialogs and progress back.
        type ScriptJob;
        fn start_macro(
            self: &Automation,
            id: usize,
            session: &Session,
            rows: &[usize],
            active: i64,
            editor: &MacroContext,
        ) -> Result<Box<ScriptJob>>;
        fn run_script_job(job: &mut ScriptJob);
        fn finish_macro(
            self: &Automation,
            job: Box<ScriptJob>,
            session: &mut Session,
        ) -> Result<MacroResult>;
        /// Stops the running job's script at once (the progress window's second Cancel).
        fn stop_script(self: &Automation);
    }
}

struct GuiPanicHandler(cxx::UniquePtr<ffi::PanicHandler>);
// SAFETY: only called on the GUI thread, the one that installed it.
unsafe impl Send for GuiPanicHandler {}
unsafe impl Sync for GuiPanicHandler {}

impl GuiPanicHandler {
    fn fatal(&self, message: &str) {
        if let Some(h) = self.0.as_ref() {
            h.fatal(message);
        }
    }
}

fn install_panic_hook(handler: cxx::UniquePtr<ffi::PanicHandler>) {
    let (gui, handler) = (std::thread::current().id(), GuiPanicHandler(handler));
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        default(info);
        // worker threads' panics end at their join; only the GUI thread's are fatal
        if std::thread::current().id() == gui {
            handler.fatal(&info.to_string());
        }
    }));
}

fn new_session() -> Box<Session> {
    Box::new(Session::default())
}

fn fmt_time(ms: i64) -> String {
    fs_core::Time(ms).to_ass()
}

fn attachment_file_name(name: &str) -> String {
    fs_core::attachments::file_name(name)
}

/// Accepts `h:mm:ss.cc`, `h:mm:ss,mmm` and offsets like `1.5s`; -1 if invalid.
fn parse_time(s: &str) -> i64 {
    let s = s.trim();
    fs_core::Time::parse_ass(s)
        .or_else(|| fs_core::Time::parse_srt(s))
        .or_else(|| fs_core::Time::parse_offset(s))
        .map_or(-1, |t| t.ms())
}

fn syntax_styles(text: &str, template_line: bool) -> Vec<u32> {
    let mut at = 0;
    let mut out = Vec::new();
    for (style, len) in fs_core::syntax::highlight(text, template_line) {
        out.push(style as u32);
        out.push(text[at..at + len].encode_utf16().count() as u32);
        at += len;
    }
    out
}

fn calltip(text: &str, pos: usize, tip: &mut String) -> Vec<usize> {
    let mut u16s = 0;
    let byte = text
        .char_indices()
        .find(|&(_, c)| {
            u16s += c.len_utf16();
            u16s > pos
        })
        .map_or(text.len(), |(i, _)| i);
    let Some(c) = fs_core::calltip::calltip(text, byte) else {
        return Vec::new();
    };
    *tip = c.text.to_owned(); // ASCII: its bytes are its UTF-16 units
    vec![
        c.highlight.start,
        c.highlight.end,
        text[..c.tag_pos].encode_utf16().count(),
    ]
}

fn translatable_blocks(text: &str) -> Vec<u32> {
    let u16s = |s: &str| s.encode_utf16().count() as u32;
    (fs_core::tags::translatable_ranges(text).into_iter())
        .flat_map(|r| [u16s(&text[..r.start]), u16s(&text[r])])
        .collect()
}

fn strip_tags(s: &str) -> String {
    fs_core::tags::strip_tags(s)
}

fn without_plain_text(s: &str) -> String {
    fs_core::tags::without_plain_text(s)
}

/// A keyframe or timecode file's text: only the header and the numbers count, so a comment or a
/// file name in another charset is no reason to refuse it.
fn read_numbers(path: &str) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn load_keyframes(path: &str) -> Result<Vec<i64>, String> {
    let text = read_numbers(path)?;
    fs_core::keyframes::parse(&text).map_err(|e| format!("{path}: {e}"))
}

fn save_keyframes(path: &str, keyframes: &[i64]) -> Result<(), String> {
    std::fs::write(path, fs_core::keyframes::write(keyframes)).map_err(|e| format!("{path}: {e}"))
}

fn load_timecodes(path: &str, frames: i64) -> Result<Vec<i64>, String> {
    use fs_core::vfr::TimeType;
    let text = read_numbers(path)?;
    let f = fs_core::vfr::Framerate::parse_timecodes(&text).map_err(|e| format!("{path}: {e}"))?;
    Ok((0..=frames.max(0))
        .map(|n| f.time_at_frame(n, TimeType::Exact))
        .collect())
}

fn save_timecodes(path: &str, timecodes: &[i64]) -> Result<(), String> {
    let f =
        fs_core::vfr::Framerate::from_timecodes(timecodes.to_vec()).map_err(|e| e.to_string())?;
    std::fs::write(path, f.to_v2_string(timecodes.len())).map_err(|e| format!("{path}: {e}"))
}

fn chapters(path: &str) -> Vec<ffi::Chapter> {
    fs_media::chapters(std::path::Path::new(path))
        .unwrap_or_default()
        .into_iter()
        .map(|(start, title)| ffi::Chapter { start, title })
        .collect()
}

fn is_plain_text(path: &str) -> bool {
    path.to_ascii_lowercase().ends_with(".txt")
        && std::fs::read(path).is_ok_and(|b| {
            let (text, _) = fs_formats::encoding::decode(&b, None);
            !text.starts_with("# timecode")
                && fs_formats::detect_format(&text, Some("txt")).is_none()
        })
}

fn subtitle_tracks(path: &str) -> Vec<ffi::SubTrack> {
    fs_media::subtitle_tracks(std::path::Path::new(path))
        .unwrap_or_default()
        .into_iter()
        .map(|t| ffi::SubTrack {
            index: t.index,
            codec: t.codec,
            language: t.language,
            title: t.title,
        })
        .collect()
}

fn read_embedded(
    video: &str,
    index: i32,
    progress: &ffi::Progress,
) -> Result<Box<EmbeddedSubs>, String> {
    EmbeddedSubs::read(video, index, |d, t| progress.report(d, t)).map(Box::new)
}

fn open_video(path: &str, cache_dir: &str, progress: &ffi::Progress) -> Result<Box<Video>, String> {
    Video::open(path, cache_dir, |d, t| progress.report(d, t)).map(Box::new)
}

fn fit_anchor(line: &[f64], rect: &[f64], align: u8) -> Vec<f64> {
    visual::fit_anchor(line, rect, align).to_vec()
}

fn smooth_figure(pts: &[f64]) -> Vec<f64> {
    visual::smooth_figure(pts)
}

fn line_projection(v: &ffi::Visual, at_x: f64, at_y: f64, storage_height: f64) -> Vec<f64> {
    visual::line_projection(v, [at_x, at_y], storage_height).to_vec()
}

fn new_renderer() -> Result<Box<Renderer>, String> {
    Renderer::new().map(Box::new)
}

fn open_audio(
    path: &str,
    track: i32,
    cache_dir: &str,
    progress: &ffi::Progress,
) -> Result<Box<Audio>, String> {
    Audio::open(path, track, cache_dir, |d, t| progress.report(d, t)).map(Box::new)
}

fn set_fonts_dir(dir: &str) {
    media::set_fonts_dir(dir);
}

fn set_audio_device(name: &str) {
    media::set_audio_device(name);
}

fn set_audio_delay(ms: i64) {
    media::set_audio_delay(ms);
}

fn set_audio_stereo(on: bool) {
    media::set_audio_stereo(on);
}

fn is_media_script(path: &str) -> bool {
    fs_media::script_kind(std::path::Path::new(path)).is_some()
}

fn set_script_options(
    vsscript: &str,
    avs_memory_max_mb: i32,
    avs_allow_ancient: bool,
    avs_sample_rate: i32,
    avs_downmixer: &str,
) {
    fs_media::set_script_options(&fs_media::ScriptOptions {
        vsscript: vsscript.into(),
        avs_memory_max_mb,
        avs_allow_ancient,
        avs_sample_rate,
        avs_downmixer: avs_downmixer.to_string(),
    });
}

fn clean_index_cache(dir: &str, used: &str, max_mb: u64, max_files: usize) {
    let dir = std::path::PathBuf::from(dir);
    // BestSource names an index "<file name>_<hash>_..."
    let used = std::path::Path::new(used)
        .file_name()
        .map(|n| format!("{}_", n.to_string_lossy()))
        .unwrap_or_default();
    std::thread::spawn(move || {
        fs_media::clean_cache(&dir, ".bsindex", &used, max_mb << 20, max_files)
    });
}

fn audio_devices() -> Vec<String> {
    fs_audio::player::output_devices()
}

fn audio_tracks(path: &str) -> Vec<ffi::SubTrack> {
    // called on the window's thread: a script not run yet is not run here. One track that stands
    // for "open it and see", which then says whether the script has audio.
    let p = std::path::Path::new(path);
    if fs_media::script_kind(p).is_some() && !fs_media::script_evaluated(p) {
        return vec![ffi::SubTrack {
            index: -1,
            codec: "script".to_string(),
            language: String::new(),
            title: String::new(),
        }];
    }
    fs_media::list_tracks(std::path::Path::new(path))
        .unwrap_or_default()
        .into_iter()
        .filter(|t| t.kind == "audio")
        .map(|t| ffi::SubTrack {
            index: t.index,
            codec: t.codec,
            language: t.language,
            title: t.title,
        })
        .collect()
}

fn preferred_track(tracks: &[ffi::SubTrack], preferred: &str) -> i32 {
    let t: Vec<_> = tracks
        .iter()
        .map(|t| (t.index, t.language.as_str(), t.title.as_str()))
        .collect();
    media::preferred_track(&t, preferred)
}

fn ycbcr_header(header: &str) -> String {
    media::ycbcr_header(header)
}

fn blank_audio(ms: i64, noise: bool) -> Box<Audio> {
    Box::new(Audio::blank(ms, noise))
}

fn new_automation(data_dir: &str, user_dir: &str) -> Box<Automation> {
    Box::new(Automation::new(data_dir, user_dir))
}
