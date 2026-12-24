# Keyboard shortcuts

These are the defaults. **File → Hotkeys** changes them and lists the commands that have no key. A command can have several keys, and each works everywhere or only in one panel. `Shift`+click on a menu command or a button sets its key directly. **Import from Aegisub...** in the same window takes over the keys you have there (in versions after 0.1.6).

`Num` means the numeric keypad.

## Everywhere

A panel's own keys, listed further down, come first while that panel has the focus.

### Files and tabs

| Key | Does |
|---|---|
| `Ctrl+O` | Open subtitles |
| `Ctrl+Shift+O` | Open a video |
| `Ctrl+S`, `Ctrl+Shift+S` | Save, save as |
| `Ctrl+T`, `Ctrl+W` | New tab, close the tab |
| `Ctrl+PgDn`, `Ctrl+PgUp` | Next, previous tab |
| `Ctrl+Q` | Show two tabs side by side |
| `F1` | Open the user guide in the browser |
| `Alt+F4` | Exit |

### Lines

| Key | Does |
|---|---|
| `Ctrl+Z`, `Ctrl+Y` | Undo, redo |
| `Ctrl+Shift+H` | History |
| `Ctrl+F`, `F3` | Find, find next |
| `Ctrl+H` | Find and replace |
| `Ctrl+Up`, `Ctrl+Down` | Previous, next line |
| `F2` | Select the line at the video's time |
| `Ctrl+D` | Duplicate lines |
| `Alt+Up`, `Alt+Down` | Move lines up, down |
| `F4`, `F5` | Join with the previous, next line |
| `Ctrl+Shift+C` | Copy columns |
| `Ctrl+Shift+V` | Paste lines over |
| `Alt+Del` | Delete the text |
| `Shift+Del` | Delete the lines |

### Video and timing

| Key | Does |
|---|---|
| `Alt+Space` | Play or pause |
| `Left`, `Right` | One frame back, forward |
| `Alt+Left`, `Alt+Right` | 10 frames back, forward (the number is in the settings) |
| `Ctrl+Left`, `Ctrl+Right` | Set the line's start, end to the video's time |
| `Shift+Left`, `Shift+Right` | Snap the line's start, end to a keyframe |
| `Ctrl+1`, `Ctrl+2` | Go to the line's start, end |
| `Ctrl+G` | Jump to a time or frame |
| `Ctrl+Num +`, `Ctrl+Num -` | Zoom in, out |
| `Ctrl+Shift+Z` | Turn the zoom off |
| `Ctrl+Space` | Focus the video slider |

### Panels and conversion

| Key | Does |
|---|---|
| `Ctrl+E` | Turn the editor on or off |
| `Ctrl+I` | Shift times panel |
| `Ctrl+M` | Style manager |
| `F9`, `F8` | Convert to ASS, SRT |
| `F10`, `F11`, `Ctrl+F12` | Convert to MicroDVD, MPL2, TMP |

## In the edit box

| Key | Does |
|---|---|
| `Enter` | Apply and go to the next line |
| `Ctrl+Enter` | Apply and stay on the line |
| `Shift+Enter` | Line break (`\N`) |
| `Ctrl+Shift+Space` | Hard space (`\h`) |
| `Ctrl+B`, `Ctrl+I` | Bold, italic |
| `Alt+1` to `Alt+4` | Primary, secondary, border, shadow colour |
| `Ctrl+,`, `Ctrl+.` | Insert the video time's distance from the line's start, to its end |
| `Ctrl+0` | Reset the size of the text field's font |

In translation mode:

| Key | Does |
|---|---|
| `Ctrl+R` | Next untranslated line |
| `Ctrl+D` | Next unconfirmed line |
| `Alt+Down` | Mark as not confirmed and go to the next line |

## In the audio display

| Key | Does |
|---|---|
| `Enter` or `G` | Commit |
| `Shift+G` | Commit and give the next line the default timing |
| `Left` or `Z`, `Right` or `X` | Previous, next line |
| `Down` or `S` | Play the selection |
| `Up` or `R` | Play the line |
| `H` | Stop |
| `Q`, `W` | Play 500 ms before, after |
| `E`, `D` | Play the first, last 500 ms |
| `T` | Play to the end |
| `0`, `.` | Play before, after the mark |
| `C`, `V` | Add lead-in, lead-out |
| `Num 4`, `Num 6` | Start 10 ms earlier, later |
| `Num -` or `Num 7`, `Num +` or `Num 9` | End 10 ms earlier, later |
| `B` | Go to the selection |
| `A`, `F` | Scroll left, right |

In karaoke mode, `Left`, `Right`, `Down` and the 10 ms keys work on the syllable. `Shift` with `Num -` or `Num +` moves the following syllables too.

The wheel scrolls, `Shift`+wheel zooms, and `Ctrl`+wheel changes the height of the display.

**Audio → Timing keys anywhere (Medusa mode)** makes the audio keys that type nothing, such as the numeric keypad's, work in the whole window.

## In the video

| Key | Does |
|---|---|
| `Space` | Play or pause |
| `;`, `L` | 5 seconds back, forward |
| `Down`, `Up` | A minute back, forward |
| `N`, `M` | Previous, next chapter |
| `,`, `.` | Previous, next file |
| `F`, `Esc` | Full screen on or off, leave full screen |
| `B` | Leave full screen and minimise |
| `Num .`, `Num 0` | Volume up, down |
| `Ctrl+C` | Copy the coordinates under the mouse |

With the points of a vector clip or drawing: `Ctrl+A` selects all of them, `W` `A` `S` `D` move the selected ones by 1 (by 0.1 with `Shift`), and `Del` removes them.

The visual tools have no keys at first. You can set them in **Hotkeys**.

## In the grid

| Key | Does |
|---|---|
| Arrows, `PgUp`, `PgDn`, `Home`, `End` | Move, and select with `Shift` |
| `Enter` | Go to the text |
| `Ctrl+A`, `Ctrl+C`, `Ctrl+X`, `Ctrl+V` | Select all, copy, cut, paste lines |

With audio open, the audio keys that the grid does not use work here too.

## In the assistants

| Key | Does |
|---|---|
| `Enter` | Accept and go on |
| `F8` | Accept and stay |
| `PgUp`, `PgDn` | Previous, next line or block |
| `Home`, `End` | Play the video, the audio |
| `Ins` | Insert the original (translation assistant) |
