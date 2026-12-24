# User guide

- [First steps](#first-steps)
- [Coming from Aegisub](#coming-from-aegisub)
- [Coming from Kainote](#coming-from-kainote)
- [Macros and scripts](#macros-and-scripts)
- [Dictionaries](#dictionaries)
- [AviSynth and VapourSynth](#avisynth-and-vapoursynth)
- [Autosaves, backups and recovery](#autosaves-backups-and-recovery)
- [Where files are kept](#where-files-are-kept)
- [Updating and removing](#updating-and-removing)
- [Troubleshooting](#troubleshooting)

Keys are listed in [SHORTCUTS.md](SHORTCUTS.md).

## First steps

1. **Open the subtitles and the video.** Drop both on the window, or use **File → Open subtitles...** (`Ctrl+O`) and **Video → Open video...** (`Ctrl+Shift+O`). A video that contains text subtitles offers to load them. Several files dropped together are paired by name, each pair in a tab of its own.
2. **Pick a line** in the grid. The video goes to it, its text is in the edit box and its times are on the audio display.
3. **Time it.** Drag the line's edges on the audio display, or put the video on a frame and press `Ctrl+Left` for the start or `Ctrl+Right` for the end. `Shift+Left` and `Shift+Right` snap them to a keyframe.
4. **Place it.** Choose a visual tool under the video and drag on the picture: the tags are written into the line. The tools cover position, movement, scale, rotation, clips and drawings.
5. **Move on.** `Enter` in the edit box applies the text and goes to the next line. `Ctrl+S` saves.

Any key can be changed in **File → Hotkeys**. `Shift`+click on a menu command or a button sets its key directly.

### Translating

Turn on **Translator mode** above the edit box. The line then has two text fields, the original and the translation, and the grid gets a column for the original. `Ctrl+R` in the text goes to the next untranslated line, and `Alt+Down` marks a line as not confirmed and goes on. **File → Save translation...** saves the translation.

### Shifting times

The **Shift times** panel (`Ctrl+I`) moves the times of the lines you choose by a time or by frames. Its **Post processor** adds lead-in and lead-out, links neighbouring lines and snaps them to keyframes.

## Coming from Aegisub

The logic is Aegisub's, so timing, tags, visual tools, macros and the export filters should behave as you know them. The layout and the default keys are Kainote's.

| From Aegisub | Here |
|---|---|
| Macros and modules | Copy `automation/autoload` and `automation/include` from Aegisub's user folder into the [user folder](#where-files-are-kept) here, or add Aegisub's folders to **Settings → Automation** (**Autoload path** and **Include path**, separated by `\|`). |
| Style storages | Copy `catalog/*.sty` into `catalog` in the user folder. |
| Hotkeys | **File → Hotkeys → Import from Aegisub...** reads Aegisub's `hotkey.json` and first shows what each key will do and what it did before. Your macros' keys come along if the macros are installed here. In versions after 0.1.6. |
| Medusa timing keys | **Audio → Timing keys anywhere (Medusa mode)**. |
| Project data in the script | Read and kept: the linked video, audio, timecodes and keyframes, the active line, and the extradata of macros. |

Aegisub's user folder is `%APPDATA%\Aegisub` on Windows, and `~/.config/aegisub` or the older `~/.aegisub` on Linux.

What Aegisub has and this program does not:

- **VSFilter.** Subtitles are always drawn by libass; there is no choice of another renderer.
- **Other video decoders.** Video is read by BestSource, or by AviSynth and VapourSynth for their scripts. There is no FFMS2.
- **Other languages.** The interface is in English and Polish.
- **Taking over options.** Aegisub's `config.json` is not read, so options have to be set again. Keys can be imported in versions after 0.1.6.
- **Several windows.** Files open in tabs of one window, and two tabs can be shown side by side.
- **A macOS build.**

Other known differences:

- Of what arch1t3cht's builds added to Aegisub, `aegisub.get_frame` is here for scripts, but the perspective tool and line folding are not.
- `aegisub.re` words some errors differently and has no `\N{name}` or `[[.x.]]`.
- LPeg is 1.1 and MoonScript 0.7.0, both newer than Aegisub's.
- A regular expression in find and replace keeps `\1c`, `\3a` and `\N` in the replacement as they are.

## Coming from Kainote

The window, the menus, translation mode and the default keys follow Kainote. Scripts with translation mode on are read and written with the same markers, so a file can go back and forth.

| From Kainote | Here |
|---|---|
| Style catalogs | Copy the `.sty` files into `catalog` in the [user folder](#where-files-are-kept). |
| Sessions | `.kls` files are not read. Save your own in **File → Last session**, as `.fses`. |
| Hydra | The **All tags** tool under the video. |
| Correcting minor errors | **Edit → Correct minor errors...** |

Known differences:

- The move tool counts from the time of the first point, not from the start of the line.
- Recombining lines and splitting by karaoke do not work in translation mode.

## Macros and scripts

FS Editor runs Aegisub Automation 4 scripts, in Lua (`.lua`) and MoonScript (`.moon`). Karaoke Templater and a few of Aegisub's other macros are included.

**For every file:** put the script in `automation/autoload` in the [user folder](#where-files-are-kept), and its modules in `automation/include`. Create the folders if they do not exist. Then choose **Automation → Reload all scripts**. The macros appear in the **Automation** menu, and each can have a key.

**For one subtitle file:** choose **Automation → Load script...**. The file remembers the script.

> [!WARNING]
> A script is a program and runs with your permissions. When a subtitle file brings scripts of its own, FS Editor asks before it loads them, and the default answer is "No". Agree only if you trust the author.

DependencyControl works as in Aegisub, and may download the modules a macro asks for.

## Dictionaries

The release packages contain Polish and English spelling dictionaries and thesauri. To add a language, put its Hunspell files (`xx_YY.aff` and `xx_YY.dic`) in `bin/dictionaries`, or in any folder you then choose in the settings, and pick the language there. A thesaurus is a pair of MyThes files, `th_xx_YY*.idx` and `.dat`.

Newer versions of the included ones: Polish from [sjp.pl](https://sjp.pl/sl/en/), English from [en-wl/wordlist](https://github.com/en-wl/wordlist/releases).

## AviSynth and VapourSynth

`.avs` and `.vpy` scripts open like any video, and can be opened as audio too. The library that runs them is not included:

- **AviSynth** needs the 64-bit [AviSynth+](https://github.com/AviSynth/AviSynthPlus): `avisynth.dll` in the system folder or next to the program, `libavisynth` on Linux.
- **VapourSynth** needs [VapourSynth](https://www.vapoursynth.com) R55 or newer with Python. The VSScript library is found by itself (`VSSCRIPT_PATH`, the registry, Python on `PATH`) or set in the video settings. A script can give keyframes in `__aegi_keyframes` and frame times in `__aegi_timecodes`.

The AviSynth options are Aegisub's: memory limit, versions older than 2.6, down-mixer and a forced sample rate. These scripts are programs too: open only the ones you trust.

## Autosaves, backups and recovery

- **Autosave:** every 60 seconds, each tab with changes is copied to the `autosave` folder. Your own file is not touched.
- **Backup:** the file as it was when you opened it is kept there as `<name>.ORIGINAL.<ext>`.
- **After a crash,** the next start offers the autosaves. You can open them at any time with **File → Open autosave...**.

Old copies are removed when the program starts, once there are more than about 100 MB of them. The newest autosave of each file stays.

## Where files are kept

| What | Windows | Linux |
|---|---|---|
| User folder: `automation`, `catalog`, `themes`, `autosave` | `%APPDATA%\FS Editor\FS Editor` | `~/.local/share/FS Editor/FS Editor` |
| Settings | registry, `HKCU\Software\FS Editor\FS Editor` | `~/.config/FS Editor/FS Editor.conf` |
| Cache: video indexes, compiled macros | `%LOCALAPPDATA%\FS Editor\FS Editor\cache` | `~/.cache/FS Editor/FS Editor` |

The cache can be deleted while the program is closed. The autosave folder can be changed in the settings.

The [`fsed` command-line tool](CLI.md) has a user folder of its own, `%APPDATA%\fs-editor` or `~/.config/fs-editor`. To run the editor's macros with it, give it the editor's folder with `--user`.

## Updating and removing

**To update,** unpack the new version into a new folder and run it from there. Settings, macros and styles are outside the program's folder, so they stay. Copy over any dictionaries you added to `bin/dictionaries`, and set the file associations again if you use them. **Help → Check for updates** tells you when there is a new version.

**To remove,** turn off the file associations in the settings, then delete the program's folder. To remove your settings, macros and autosaves as well, delete the places listed [above](#where-files-are-kept).

## Troubleshooting

**Windows warns about an unknown publisher.** The program is not signed. Check the ZIP against `SHA256SUMS.txt` from the same release:

```powershell
Get-FileHash FS-Editor-<version>-windows-x64.zip
```

**It does not start on Linux.** The packages are built and tested on Ubuntu 22.04 and need glibc and libstdc++ at least that new. Run `bin/fsed` in a terminal to see the message.

**The letters are wrong after opening.** The encoding was guessed wrong, which happens with short files that are not Unicode. Use **File → Import and export → Open subtitles with encoding...**.

**A macro is missing from the menu.** Look for the error in **File → Show / Hide log window** and in **Automation → Automation manager**. Check that the script is in the editor's user folder, not in Aegisub's or in that of the command-line tool.

**A `.avs` or `.vpy` file does not open.** [AviSynth+ or VapourSynth](#avisynth-and-vapoursynth) has to be installed.

**A subtitle file opens in another program.** Windows puts the choice made in Explorer first. Change it there with **Open with → Choose another app**.

Known limitations of each version are in its [release notes](releases). If your problem is not here, [open an issue](https://github.com/Ognisty321/fs-editor/issues/new/choose).
