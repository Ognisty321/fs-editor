# Features

The [user guide](GUIDE.md) explains how to use them, and [SHORTCUTS.md](SHORTCUTS.md) has the keys.

## Files and formats

- **Lossless ASS and SSA.** The BOM, line endings, comments, unknown sections, `[Fonts]`, `[Graphics]` and Aegisub project data survive untouched. An unedited line is written back from its original text.
- **Reads and writes** ASS, SSA, SRT, WebVTT, MPL2, MicroDVD, TMP and TTXT, and imports plain text.
- **Exports** to EBU STL, Adobe Encore and TranStation too, through export filters as in Aegisub.
- **Encodings** are detected (UTF-8, UTF-16, Windows-1250 and others), or chosen by hand when the guess is wrong.
- **Subtitles inside a video** (ASS, SSA and SRT tracks) can be loaded from it.
- **Tabs.** Each file has its own document, video, audio and undo history. Two tabs can be shown side by side and compared.
- **Safety.** Autosave, a copy of each file as it was opened, recovery after a crash, an undo history you can jump around in, and sessions that can be saved to a file.

## Video

- Frame-accurate decoding with BestSource, including variable frame rate (v1 and v2 timecodes), interlaced and turned videos.
- Subtitles drawn by libass, colour conversion in shaders, warnings about HDR and untagged colours.
- Keyframes, timecodes and chapters. Keyframes and timecodes files also work without the video.
- Zoom, full screen, player mode, a detachable video window and an overscan mask.
- Frames saved or copied with subtitles, without them, or subtitles alone.
- Dummy video for working without a file.
- `.avs` and `.vpy` scripts as video and audio, when [AviSynth+ or VapourSynth](GUIDE.md#avisynth-and-vapoursynth) is installed.

## Typesetting

- Visual tools on the video: `\pos`, `\move`, `\org`, scale, Z and X/Y rotation, rectangle and vector `\clip`/`\iclip`, `\p` drawings.
- Positioning and scaling by a rectangle, and a tool with sliders for any tag.
- Style manager with storages, a style editor with preview, and font catalogues.
- Colour dialog with an eyedropper, tag suggestions and highlighting in the edit box.
- Font collector, including fonts attached to an MKV, and an attachments window.
- Resolution resampling.

## Audio and timing

- Waveform and spectrogram, drawn on the GPU, with several qualities, scales and colours.
- Karaoke mode: splitting, joining and timing syllables, `\k`, `\kf` and `\ko`.
- Snapping to keyframes and to other lines. Times can also be dragged in the grid.
- Kainote's shift times panel, by time, by frames, or to the video or audio position.
- Post-processor: lead-in and lead-out, linking of adjacent lines, keyframe snapping.
- Kanji timer, frame rate change, times made continuous.
- Medusa mode, in which the timing keys work in the whole window.
- Saving a selection as WAV.

## Translation and checking

- Kainote's translation mode: two text fields, a column for the original, lines marked as not confirmed, and matching the translation to the original.
- Translation and styling assistants.
- Pasting a translation from a subtitle or text file.
- Hunspell spell checking and a thesaurus, with Polish and English included.
- Filters by style, comments, untranslated and unconfirmed lines. Characters per second and line lengths in the grid.
- Find and replace with regular expressions, in all tabs and in files on disk. "Select lines" as in Aegisub, and "Correct minor errors" with your own rules.

## Automation

- Aegisub Automation 4 macros and export filters in Lua and MoonScript, on LuaJIT.
- `karaskel`, Karaoke Templater, `aegisub.re`, `aegisub.unicode`, `lfs` and the other modules scripts expect. DependencyControl works.
- A macro can have its own key, and runs without blocking the window. One that hangs can be stopped.
- A question before loading scripts that a subtitle file brings.

## Program

- English and Polish interface.
- Dark and light themes, and your own colours.
- A hotkey editor: any menu command, macro or visual tool takes any number of keys, each everywhere or only in the video, the audio, the grid, the edit box or an assistant. It imports Aegisub's `hotkey.json` (in versions after 0.1.6).
- A toolbar you can rearrange and grid columns you can hide.
- File associations on Windows.
- A check for updates that is off until you turn it on.
