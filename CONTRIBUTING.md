# Contributing

Bug reports, ideas, translations and code are all welcome.

## Reporting a problem

Use the [bug form](https://github.com/Ognisty321/fs-editor/issues/new/choose). The version (**Help → About**), your system, the steps and a small sample file usually decide whether a bug can be found. If Aegisub handles the same file differently, say how.

Do not attach files you may not share: a few lines that show the problem are enough. Security problems go through [SECURITY.md](SECURITY.md).

## What fits

- **Where a feature is in both Aegisub and Kainote, Aegisub's behaviour wins:** algorithms, frame and time maths, and the Automation 4 API.
- **The layout, the default keys and features only Kainote has** follow Kainote.
- **No code, icons or translations from Kainote.** It is GPL-3.0 and this project is BSD-3-Clause, so only its behaviour is a source. The rules are in [kainote-ui.md](docs/research/kainote-ui.md#0-licence-and-clean-room-rules).
- **Files must survive.** A change must not alter lines or sections that the user did not edit.
- **The window must not wait.** Work that can take long on a script of tens of thousands of lines does not belong on the GUI thread.

For anything large, open an issue first, so that we agree on the direction before you spend time on it.

## Sending a change

1. Set up a build with [BUILDING.md](docs/BUILDING.md). The core and the command-line tool need only Rust and a C compiler.
2. Read the part of [ARCHITECTURE.md](docs/ARCHITECTURE.md) you are going to touch. Editing logic belongs in the Rust core, with a test. The Qt code shows state and sends commands.
3. Run what CI runs first:

   ```bash
   cargo fmt --all --check && cargo clippy --locked -- -D warnings && cargo test --locked
   ```

   For changes in the window, also run `tools/smoke.sh` ([TESTING.md](docs/TESTING.md#gui-smoke-tests)).
4. Open a pull request that says what changes for the user, with a screenshot if it can be seen. Update the page in [docs](docs/README.md) that describes it.

## Translations

The interface's texts are in [app/translations](app/translations), in Qt's `.ts` format, which Qt Linguist opens. To add a language, start from the Polish file, and open an issue if you need help adding it to the build.

Contributions are accepted under the project's [BSD 3-Clause license](LICENSE).
