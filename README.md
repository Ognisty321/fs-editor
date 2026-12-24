<div align="center">

<img src="app/appicon/fsed.svg" alt="FS Editor logo" width="112">

# FS Editor

**A fast, cross-platform ASS/SSA subtitle editor for typesetting, timing and translation.**<br>
Aegisub's logic and Automation 4 scripts, Kainote's layout and workflow.

[![CI](https://github.com/Ognisty321/fs-editor/actions/workflows/ci.yml/badge.svg)](https://github.com/Ognisty321/fs-editor/actions/workflows/ci.yml)
[![Latest release](https://img.shields.io/github/v/release/Ognisty321/fs-editor?label=release)](https://github.com/Ognisty321/fs-editor/releases/latest)
[![License: BSD-3-Clause](https://img.shields.io/badge/license-BSD--3--Clause-blue)](LICENSE)
![Platforms](https://img.shields.io/badge/platforms-Windows%20%7C%20Linux-lightgrey)

[**Download**](https://github.com/Ognisty321/fs-editor/releases/latest) • [User guide](docs/GUIDE.md) • [Shortcuts](docs/SHORTCUTS.md) • [Coming from Aegisub or Kainote](#coming-from-aegisub-or-kainote) • [All docs](docs/README.md)

<img src="docs/images/main-window.png" alt="FS Editor's main window: the English name typeset onto a Japanese station sign with the position tool, the line's waveform, the edit box with its tags, the subtitle grid and the shift times panel" width="900">

</div>

- **Your macros run.** Timing, ASS handling and the Automation 4 Lua API follow Aegisub, so existing macros, `karaskel`, `kara-templater` and DependencyControl scripts run unchanged.
- **Your files stay yours.** A file that is opened and saved without edits comes out byte-for-byte identical, and a line you did not touch is written back from its original text.
- **Big scripts stay quick.** Tens of thousands of lines, heavy `\p` drawings and long-running macros do not freeze the window. Video and audio are drawn on the GPU.

> [!NOTE]
> FS Editor is in early development (0.1.x). Every release is built and smoke-tested by CI on Windows and Linux. There is no macOS build yet.

## Download

Get the ZIP for your system, unpack it anywhere and run the program:

| System | Version 0.1.6 | Size | Run |
|---|---|---|---|
| Windows 10/11, 64-bit | [FS-Editor-0.1.6-windows-x64.zip](https://github.com/Ognisty321/fs-editor/releases/download/v0.1.6/FS-Editor-0.1.6-windows-x64.zip) | 37 MB | `bin\fsed.exe` |
| Linux x86-64, Ubuntu 22.04 or newer | [FS-Editor-0.1.6-linux-x64.zip](https://github.com/Ognisty321/fs-editor/releases/download/v0.1.6/FS-Editor-0.1.6-linux-x64.zip) | 79 MB | `bin/fsed` |

What changed is in the [release notes](https://github.com/Ognisty321/fs-editor/releases/latest).

There is no installer and nothing else to install. Qt, FFmpeg, libass, Aegisub's automation scripts, and Polish and English dictionaries are inside. `SHA256SUMS.txt` in the same release has the checksums.

Then drop a subtitle file and a video on the window. The [first steps](docs/GUIDE.md#first-steps) take you from there to a timed and typeset line.

> [!TIP]
> The program does not contact the network on its own unless you turn on the daily update check in the settings. Macros such as DependencyControl may.

## What it does

<img src="docs/images/demo.webp" alt="Animation: the text LANTERN HILL is dragged onto the station sign while its position tag changes in the edit box, then a song line lights up syllable by syllable as the playhead crosses the spectrogram" width="900">

<table>
<tr>
<td width="50%"><img src="docs/images/karaoke.png" alt="Karaoke mode: the syllables of a song line marked on the spectrogram, with the line highlighted syllable by syllable in the video"></td>
<td width="50%"><img src="docs/images/translation.png" alt="Translation mode in the light theme: English originals and Polish translations side by side in the grid, in two text fields and on the video"></td>
</tr>
<tr>
<td><b>Karaoke</b> on the waveform or the spectrogram, syllable by syllable</td>
<td><b>Translation</b> with the original beside it, here in the light theme</td>
</tr>
</table>

- **Typesetting.** Position, movement, rotation, scale, clips and drawings are set on the video itself, on several lines at once if you like. libass draws the preview.
- **Timing.** Waveform and spectrogram, keyframe snapping, frame-accurate video with variable frame rate, a shift times panel and a post-processor for lead-ins and linking.
- **Translation and checking.** Original and translation side by side, assistants for translating and styling, spell checking with a thesaurus, and filters for what is untranslated or not confirmed.
- **Automation.** Aegisub Automation 4 macros and export filters in Lua and MoonScript, running on LuaJIT.
- **Formats.** ASS, SSA, SRT, WebVTT, MPL2, MicroDVD, TMP and TTXT, with encoding detection. Export to EBU STL, Adobe Encore and TranStation. AviSynth and VapourSynth scripts open as video.
- **Your way.** English and Polish interface, colour themes, files in tabs or side by side, and any key for any command, everywhere or in one panel only.

The [full list of features](docs/FEATURES.md) has the rest.

## Coming from Aegisub or Kainote

| You have | What to do |
|---|---|
| Aegisub macros | Copy them into `automation` in [the user folder](docs/GUIDE.md#where-files-are-kept), or point the settings at Aegisub's own folder |
| Style storages or catalogs (`.sty`) | Copy them into `catalog` in the user folder |
| Kainote's keys in your fingers | They are the defaults: see [the shortcuts](docs/SHORTCUTS.md) |
| Aegisub's keys in your fingers | **File → Hotkeys → Import from Aegisub...** takes them over, per panel as in Aegisub (in versions after 0.1.6) |
| Scripts in Kainote's translation mode | Open them; the same markers are read and written |

The guide lists the known differences [from Aegisub](docs/GUIDE.md#coming-from-aegisub) and [from Kainote](docs/GUIDE.md#coming-from-kainote).

## Command line

The same core also runs without a window, for batch work and scripts:

```bash
# delay everything after 10 minutes by 1.2 s
fsed shift ep01.ass --by 1.2s --after 0:10:00.00 --in-place

# lines above 20 characters per second, tags stripped
fsed lines ep01.ass --dialogue --min-cps 20 --strip

# convert to SRT in Windows-1250
fsed convert ep01.ass -o ep01.srt --out-encoding windows-1250 --no-bom
```

This tool is a separate program, also named `fsed`, and the packages do not include it yet: [build it](docs/BUILDING.md#1-core-and-cli) with Rust and a C compiler. [CLI.md](docs/CLI.md) describes every command.

## Documentation

| For | Read |
|---|---|
| Using the editor | [User guide](docs/GUIDE.md), [shortcuts](docs/SHORTCUTS.md), [features](docs/FEATURES.md) |
| What changed | [Release notes](docs/releases) |
| Batch work | [Command-line tool](docs/CLI.md) |
| Working on the code | [Contributing](CONTRIBUTING.md), [building](docs/BUILDING.md), [testing](docs/TESTING.md), [architecture](docs/ARCHITECTURE.md) |

## Help and contributing

Something is wrong or missing? See [troubleshooting](docs/GUIDE.md#troubleshooting), then [open an issue](https://github.com/Ognisty321/fs-editor/issues/new/choose). A sample file and the steps help most, and "Aegisub does this differently" is a useful report too. [CONTRIBUTING.md](CONTRIBUTING.md) is for code and translations, [SECURITY.md](SECURITY.md) for security problems.

## License and acknowledgements

FS Editor is under the [BSD 3-Clause license](LICENSE). The licences of its dependencies and bundled files are in [THIRD_PARTY.md](THIRD_PARTY.md).

- [Aegisub](https://github.com/TypesettingTools/Aegisub) is the model for the editor's logic, and its Automation 4 scripts and libraries are bundled under their licences.
- [Kainote](https://github.com/bjakja/Kainote) is the model for the layout, recreated from the program's behaviour without copying its code.
- [BestSource](https://github.com/vapoursynth/bestsource), [libass](https://github.com/libass/libass), FFmpeg, Qt and LuaJIT do the heavy lifting, and the icons are [Tabler Icons](https://tabler.io/icons).
