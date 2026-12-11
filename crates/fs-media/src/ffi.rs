//! cxx bridge to the C++ media layer (`cpp/fsmedia.h`, glue in `cpp/bridge.cpp`).

pub struct ProgressSink<'a>(pub Box<dyn FnMut(i64, i64) -> bool + 'a>);

impl ProgressSink<'_> {
    /// Called from C++; a panic cannot unwind through the FFI boundary, so
    /// it cancels the operation instead.
    fn report(&mut self, done: i64, total: i64) -> bool {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (self.0)(done, total)))
            .unwrap_or(false)
    }
}

#[cxx::bridge(namespace = "fsmedia::ffi")]
pub(crate) mod bridge {
    #[derive(Debug, Clone)]
    struct TrackInfo {
        index: i32,
        kind: String,
        codec: String,
        language: String,
        title: String,
        is_default: bool,
    }

    struct FontFile {
        name: String,
        data: Vec<u8>,
    }

    /// A line for a script that is brought up to date by its changed lines: its times, and
    /// where in the text given along with it is what libass reads of it, a Matroska block's
    /// text (`ReadOrder,Layer,Style,Name,MarginL,MarginR,MarginV,Effect,Text`).
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    struct FreshEvent {
        start_ms: i64,
        duration_ms: i64,
        begin: usize,
        end: usize,
    }

    struct Chapter {
        start_ms: i64,
        title: String,
    }

    struct SubPacket {
        start_ms: i64,
        duration_ms: i64,
        text: String,
    }

    #[derive(Debug, Clone)]
    struct VideoProps {
        width: i32,
        height: i32,
        num_frames: i64,
        fps_num: i32,
        fps_den: i32,
        sar_num: i32,
        sar_den: i32,
        duration_s: f64,
        pixel_format: String,
        matrix: String,
        /// AVColorSpace and AVColorRange of the first frame (2 and 0: unspecified).
        colorspace: i32,
        color_range: i32,
        /// HDR transfer or wide gamut primaries.
        hdr: bool,
    }

    /// A frame's planes as the decoder gives them, and what takes them to RGB (`FramePlanes` in
    /// `fsmedia.h`).
    #[derive(Debug, Clone, Copy, Default, PartialEq)]
    struct PlaneLayout {
        /// False for a frame that has no planes here; `Video::frame_into` is the way then.
        planar: bool,
        /// False when a buffer was too small and nothing was copied.
        copied: bool,
        width: i32,
        height: i32,
        chroma_width: i32,
        chroma_height: i32,
        /// Of a sample: 1, or 2 (native-endian).
        bytes: i32,
        /// R, G and B in 0..1 (to be clamped), each the sum of its four factors times Y, U, V and
        /// 1, with a sample as 0..1 of the bits it is stored in.
        to_rgb: [f32; 12],
        /// Where the first chroma sample lies, in luma samples from the first luma sample.
        chroma_x: f32,
        chroma_y: f32,
        /// The most a chroma value interpolated along a row can be, as a sample is 0..1.
        chroma_top: f32,
    }

    #[derive(Debug, Clone, Copy)]
    struct AudioProps {
        sample_rate: i32,
        channels: i32,
        num_samples: i64,
        is_float: bool,
        bits: i32,
        start_time_s: f64,
    }

    extern "Rust" {
        type ProgressSink<'a>;
        fn report(self: &mut ProgressSink<'_>, done: i64, total: i64) -> bool;
    }

    unsafe extern "C++" {
        include!("fs-media/cpp/bridge.h");

        #[namespace = "fsmedia"]
        type VideoSource;
        #[namespace = "fsmedia"]
        type AudioSource;
        #[namespace = "fsmedia"]
        type SubtitleRenderer;

        fn list_tracks(path: &str) -> Result<Vec<TrackInfo>>;
        fn attached_fonts(path: &str) -> Result<Vec<FontFile>>;
        fn chapters(path: &str) -> Result<Vec<Chapter>>;
        fn subtitle_packets(
            path: &str,
            index: i32,
            how: i32,
            progress: &mut ProgressSink<'_>,
            out: &mut Vec<SubPacket>,
        ) -> Result<String>;

        fn set_script_options(
            vsscript: &str,
            avs_memory_max_mb: i32,
            avs_allow_ancient: bool,
            avs_sample_rate: i32,
            avs_downmixer: &str,
        );
        fn load_vapoursynth(library: &str) -> Result<()>;
        fn load_avisynth() -> Result<()>;
        fn script_evaluated(path: &str) -> bool;

        fn open_video(
            path: &str,
            track: i32,
            cache_dir: &str,
            progress: &mut ProgressSink<'_>,
        ) -> Result<UniquePtr<VideoSource>>;
        fn video_props(v: &VideoSource) -> VideoProps;
        fn video_timestamps(v: &VideoSource) -> Vec<i64>;
        fn video_keyframes(v: &VideoSource) -> Vec<i64>;
        fn video_linear(v: &VideoSource) -> bool;
        fn video_exact(v: &VideoSource) -> bool;
        fn video_set_matrix(v: Pin<&mut VideoSource>, matrix: u8, range: u8);
        fn video_frame_rgba(v: Pin<&mut VideoSource>, n: i64, out: &mut [u8]) -> Result<()>;
        fn video_frame_planes(
            v: Pin<&mut VideoSource>,
            n: i64,
            y: &mut [u8],
            u: &mut [u8],
            v_plane: &mut [u8],
        ) -> Result<PlaneLayout>;

        fn open_audio(
            path: &str,
            track: i32,
            cache_dir: &str,
            progress: &mut ProgressSink<'_>,
        ) -> Result<UniquePtr<AudioSource>>;
        fn audio_props(a: &AudioSource) -> AudioProps;
        fn audio_fill(a: Pin<&mut AudioSource>, start: i64, out: &mut [f32]) -> Result<()>;
        fn audio_fill_mono(a: Pin<&mut AudioSource>, start: i64, out: &mut [i16]) -> Result<()>;
        fn audio_fill_mid_side(
            a: Pin<&mut AudioSource>,
            start: i64,
            mid: &mut [i16],
            side: &mut [i16],
        ) -> Result<()>;
        fn audio_seeks(a: &AudioSource) -> bool;
        type AudioCancel;
        fn audio_canceller(a: &AudioSource) -> SharedPtr<AudioCancel>;
        fn audio_cancel(c: &AudioCancel);

        fn new_subtitle_renderer() -> Result<UniquePtr<SubtitleRenderer>>;
        fn subs_set_fonts(r: Pin<&mut SubtitleRenderer>, family: &str, dir: &str);
        fn subs_add_font(r: Pin<&mut SubtitleRenderer>, name: &str, data: &[u8]);
        fn subs_refresh_fonts(r: Pin<&mut SubtitleRenderer>);
        fn subs_set_script(r: Pin<&mut SubtitleRenderer>, ass: &str) -> Result<()>;
        fn subs_set_frame_script(r: Pin<&mut SubtitleRenderer>, ass: &str) -> Result<()>;
        fn subs_show_whole(r: Pin<&mut SubtitleRenderer>);
        fn subs_events_are(r: &SubtitleRenderer, starts: &[i64], durations: &[i64]) -> bool;
        fn subs_replace_events(
            r: Pin<&mut SubtitleRenderer>,
            at: &[i32],
            fresh: &[FreshEvent],
            text: &[u8],
        ) -> Result<bool>;
        fn subs_rearrange_events(
            r: Pin<&mut SubtitleRenderer>,
            from: &[i32],
            fresh: &[FreshEvent],
            text: &[u8],
        ) -> Result<bool>;
        fn subs_bounds(
            r: Pin<&mut SubtitleRenderer>,
            ms: i64,
            w: i32,
            h: i32,
            bounds: &mut [i32],
        ) -> Result<bool>;
        fn subs_blend(
            r: Pin<&mut SubtitleRenderer>,
            ms: i64,
            w: i32,
            h: i32,
            vw: i32,
            vh: i32,
            rgba: &mut [u8],
        ) -> Result<bool>;
        fn subs_overlay(
            r: Pin<&mut SubtitleRenderer>,
            ms: i64,
            w: i32,
            h: i32,
            vw: i32,
            vh: i32,
            rgba: &mut [u8],
        ) -> Result<bool>;
        #[allow(clippy::too_many_arguments)]
        fn subs_overlay_box(
            r: Pin<&mut SubtitleRenderer>,
            ms: i64,
            w: i32,
            h: i32,
            vw: i32,
            vh: i32,
            rgba: &mut [u8],
            bounds: &mut [i32],
        ) -> Result<i32>;
    }
}

// The C++ objects are used from one thread at a time (callers wrap them in a
// Mutex or own them exclusively); none of them touch thread-local state.
unsafe impl Send for bridge::VideoSource {}
unsafe impl Send for bridge::AudioSource {}
unsafe impl Send for bridge::SubtitleRenderer {}
// an atomic flag
unsafe impl Send for bridge::AudioCancel {}
unsafe impl Sync for bridge::AudioCancel {}
