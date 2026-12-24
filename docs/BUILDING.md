# Building from source

You can build as much as you need: the core and the `fsed` command-line tool take Rust and a C compiler, and video, audio and the window add the media libraries and Qt. The versions CI uses are in [ci.yml](../.github/workflows/ci.yml).

| You want | Steps |
|---|---|
| The command-line tool | [1](#1-core-and-cli) |
| The command-line tool with the `media` commands | [1](#1-core-and-cli), [2](#2-media-libraries) |
| The editor | [2](#2-media-libraries), [3](#3-gui) |
| The ZIP that releases ship | [2](#2-media-libraries), [3](#3-gui), [4](#4-zip-package) |

## What you need

| Tool | Needed for |
|---|---|
| Rust 1.100 (installed by `rustup` from [rust-toolchain.toml](../rust-toolchain.toml)) | everything |
| A C/C++ compiler: MSVC, GCC or Clang | LuaJIT, media and GUI |
| [vcpkg](https://vcpkg.io) (`VCPKG_ROOT`, or the copy bundled with Visual Studio) | video and audio |
| Qt 6.8+ with Qt Shader Tools, CMake 3.28+ | GUI |

On Linux, vcpkg and ALSA also need system packages (Ubuntu):

```bash
sudo apt-get install -y libasound2-dev ninja-build nasm libgl1-mesa-dev libxkbcommon-dev autoconf-archive bison flex gperf zip libxcb-cursor0
```

> [!IMPORTANT]
> On Windows, the `NoDefaultCurrentDirectoryInExePath` environment variable breaks the LuaJIT build, because `msvcbuild.bat` runs `minilua` from the current directory. Unset it for the build, e.g. `env -u NoDefaultCurrentDirectoryInExePath cargo build`.

Get the source. The commands on this page are for Bash (Git Bash on Windows) and start in the repository's folder:

```bash
git clone https://github.com/Ognisty321/fs-editor.git && cd fs-editor
```

## 1. Core and CLI

The core and `fsed` need only Rust and a C compiler:

```bash
cargo build --release -p fs-cli
```

The binary is written to `target/release/fsed`.

## 2. Media libraries

FFmpeg, libass and BestSource are installed from [vcpkg.json](../vcpkg.json) by a script that records their location in `.cargo/config.toml` (for cargo) and prints the directory to pass to CMake as `FS_DEPS_DIR`.

Windows:

```bash
pwsh tools/deps.ps1
```

Linux and macOS (requires `VCPKG_ROOT`):

```bash
tools/deps.sh
```

The libraries go outside the repository (`%LOCALAPPDATA%\fs-editor\deps` or `~/.cache/fs-editor/deps`) because vcpkg's FFmpeg port cannot handle spaces in paths.

With the media libraries in place, build the CLI with the `media` feature to get the `fsed media` commands:

```bash
cargo build --release -p fs-cli --features media
```

## 3. GUI

CMake builds the GUI and pulls in the Rust core through Corrosion. Pass the Qt location and the libraries from step 2 at configure time.

Windows (Visual Studio 2026):

```bash
cmake -S app --preset windows -DCMAKE_PREFIX_PATH=C:/Qt/6.12.0/msvc2022_64 -DFS_DEPS_DIR="$LOCALAPPDATA/fs-editor/deps/installed/x64-windows"
```

```bash
cmake --build app/build-windows --config Release
```

Linux:

CI builds the editor and its media dependencies on Ubuntu 22.04 with GCC 12. To reproduce the Linux release on 22.04, install `g++-12` and CMake 3.28+ and run `export CC=gcc-12 CXX=g++-12` before step 2. Building on a newer distribution can raise the minimum glibc and libstdc++ versions the ZIP requires.

```bash
cmake -S app --preset unix -DCMAKE_PREFIX_PATH=$HOME/Qt/6.12.0/gcc_64 -DFS_DEPS_DIR=$HOME/.cache/fs-editor/deps/installed/x64-linux-dynamic
```

```bash
cmake --build app/build-unix
```

macOS has not been built yet. The scripts and CMake files are written with it in mind (`tools/deps.sh` picks the macOS triplet), but expect to fix things on the way.

The `windows-dev` preset builds the core with the `gui-dev` cargo profile (no LTO, incremental), which makes rebuilds during GUI work much faster.

## 4. ZIP package

CPack assembles the program, Qt, the media libraries and the bundled automation scripts into a ZIP. Two things that the release packages contain come from scripts of their own. Fetch the Polish and English dictionaries and thesauri, and write the licences of the linked Rust crates:

```bash
python tools/dictionaries.py ../dictionaries
```

```bash
python tools/licences.py ../rust-crates.txt
```

Then add both to the configure command from step 3, with absolute paths: `-DFS_DICTIONARIES_DIR=<folder>` and `-DFS_CRATE_LICENCES=<file>`. Without them the ZIP has no dictionaries and no `licenses/rust-crates.txt`.

Then package on Windows or Linux:

```bash
cd app/build-windows && cpack -C Release
```

```bash
cd app/build-unix && cpack
```

The Linux package uses the RUNPATH `$ORIGIN/../lib`. The Ubuntu build includes `libxcb-cursor.so.0` for Qt's XCB plugin. It uses the desktop's remaining X11/XCB, OpenGL and audio libraries.
