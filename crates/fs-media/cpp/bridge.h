// cxx glue between fsmedia (fsmedia.h) and Rust (src/ffi.rs).
#pragma once

#include <cstdint>
#include <memory>

#include "fsmedia.h"
#include "rust/cxx.h"

namespace fsmedia::ffi {

struct TrackInfo;
struct FontFile;
struct Chapter;
struct SubPacket;
struct VideoProps;
struct PlaneLayout;
struct AudioProps;
struct ProgressSink;
struct FreshEvent;

rust::Vec<TrackInfo> list_tracks(rust::Str path);
rust::Vec<FontFile> attached_fonts(rust::Str path);
rust::Vec<Chapter> chapters(rust::Str path);
rust::String subtitle_packets(rust::Str path, int32_t index, int32_t how, ProgressSink &progress,
                              rust::Vec<SubPacket> &out);

void set_script_options(rust::Str vsscript, int32_t avs_memory_max_mb, bool avs_allow_ancient, int32_t avs_sample_rate,
                        rust::Str avs_downmixer);
void load_vapoursynth(rust::Str library);
void load_avisynth();
bool script_evaluated(rust::Str path);

std::unique_ptr<VideoSource> open_video(rust::Str path, int32_t track, rust::Str cache_dir, ProgressSink &progress);
VideoProps video_props(const VideoSource &v);
rust::Vec<int64_t> video_timestamps(const VideoSource &v);
rust::Vec<int64_t> video_keyframes(const VideoSource &v);
bool video_linear(const VideoSource &v);
bool video_exact(const VideoSource &v);
void video_set_matrix(VideoSource &v, uint8_t matrix, uint8_t range);
void video_frame_rgba(VideoSource &v, int64_t n, rust::Slice<uint8_t> out);
PlaneLayout video_frame_planes(VideoSource &v, int64_t n, rust::Slice<uint8_t> y, rust::Slice<uint8_t> u,
                               rust::Slice<uint8_t> v_plane);

std::unique_ptr<AudioSource> open_audio(rust::Str path, int32_t track, rust::Str cache_dir, ProgressSink &progress);
AudioProps audio_props(const AudioSource &a);
void audio_fill(AudioSource &a, int64_t start, rust::Slice<float> out);
void audio_fill_mono(AudioSource &a, int64_t start, rust::Slice<int16_t> out);
void audio_fill_mid_side(AudioSource &a, int64_t start, rust::Slice<int16_t> mid, rust::Slice<int16_t> side);
bool audio_seeks(const AudioSource &a);
/// The flag that stops the source's reads, to set from another thread.
using AudioCancel = std::atomic_bool;
std::shared_ptr<AudioCancel> audio_canceller(const AudioSource &a);
void audio_cancel(const AudioCancel &c);

std::unique_ptr<SubtitleRenderer> new_subtitle_renderer();
void subs_set_fonts(SubtitleRenderer &r, rust::Str family, rust::Str dir);
void subs_add_font(SubtitleRenderer &r, rust::Str name, rust::Slice<const uint8_t> data);
void subs_refresh_fonts(SubtitleRenderer &r);
void subs_set_script(SubtitleRenderer &r, rust::Str ass);
void subs_set_frame_script(SubtitleRenderer &r, rust::Str ass);
void subs_show_whole(SubtitleRenderer &r);
bool subs_events_are(const SubtitleRenderer &r, rust::Slice<const int64_t> starts,
                     rust::Slice<const int64_t> durations);
bool subs_replace_events(SubtitleRenderer &r, rust::Slice<const int32_t> at, rust::Slice<const FreshEvent> fresh,
                         rust::Slice<const uint8_t> text);
bool subs_rearrange_events(SubtitleRenderer &r, rust::Slice<const int32_t> from,
                           rust::Slice<const FreshEvent> fresh, rust::Slice<const uint8_t> text);
bool subs_bounds(SubtitleRenderer &r, int64_t ms, int32_t w, int32_t h, rust::Slice<int32_t> bounds);
bool subs_blend(SubtitleRenderer &r, int64_t ms, int32_t w, int32_t h, int32_t vw, int32_t vh, rust::Slice<uint8_t> rgba);
bool subs_overlay(SubtitleRenderer &r, int64_t ms, int32_t w, int32_t h, int32_t vw, int32_t vh,
                  rust::Slice<uint8_t> rgba);
int32_t subs_overlay_box(SubtitleRenderer &r, int64_t ms, int32_t w, int32_t h, int32_t vw, int32_t vh,
                         rust::Slice<uint8_t> rgba, rust::Slice<int32_t> bounds);

}  // namespace fsmedia::ffi
