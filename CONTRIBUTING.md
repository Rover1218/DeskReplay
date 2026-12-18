# Contributing to DeskReplay

Thanks for wanting to help! Bug reports, ideas and code are all welcome. So are
reports of how it runs on your PC, above all with AMD graphics.

## Before you start

- **Want to write code?** Pick an
  [open issue](https://github.com/Rover1218/DeskReplay/issues) and say there that you are
  working on it. If yours isn't there, open one first.
- **Found a bug?** [Open an issue](https://github.com/Rover1218/DeskReplay/issues/new/choose)
  with what you did, what happened, and your DeskReplay and Windows versions.
- **Want to change something big?** Open an issue before you write the code, so we
  can agree on the idea first.
- **Found a security problem?** Don't open an issue; see [SECURITY.md](SECURITY.md).

Some things DeskReplay won't do, so please don't spend time on them:

- put anything into games or hook them (anti-cheat may react);
- get around protected video;
- go online for anything but its own updates;
- hold raw video in RAM, or encode a clip a second time to save it;
- bring along a browser, FFmpeg or another large runtime.

## Building

You need Windows 11, [Rust](https://rustup.rs) and the Visual Studio C++ build
tools.

```powershell
git clone https://github.com/Rover1218/DeskReplay
cd DeskReplay
cargo test
cargo build --release
```

`target\release\deskreplay.exe` is the app; with "setup" in its name it is the
setup. How the code is put together is in
[docs/how-it-works.md](docs/how-it-works.md).

### Trying your change

Run a copy of its own, so your everyday one keeps its settings:

```powershell
$env:DESKREPLAY_HOME = "Try"
.\target\release\deskreplay.exe
```

A name alone is a folder in `%LOCALAPPDATA%\DeskReplay`; a full path works too.
`DESKREPLAY_THEME` can be `light` or `dark`. With `--snapshot some\folder` the app
saves a picture of each page of its window and closes.

### Trying updates

A test copy never looks for updates, unless it is built with an address of its own:

```powershell
$env:DESKREPLAY_FEED = "http://127.0.0.1:8765/"
```

Put an `update.json` and a `DeskReplay-Setup.exe` of a higher version there. The offer
must be signed: `scripts\make-keys.ps1` makes a key, and `scripts\sign-update.ps1`
writes the offer. Your own key replaces `res\update-key.txt`; don't commit that.

`scripts\portable.ps1 -Program some\deskreplay.exe` makes the portable zip. Set
`DESKREPLAY_HOME` to `.` for a portable test copy, so its files stay in its `data` folder.

### The pictures

With `DESKREPLAY_SAMPLE` set to a scale such as `144`, a test copy shows made-up
folders, speakers and microphones. Its graphics chips and the This PC page stay real.
`python scripts\pictures.py` uses that to make the pictures in
`docs\pictures`, and `python scripts\film.py` makes the film. They need Python with
Pillow and NumPy, and the film needs FFmpeg.

## Making a change

1. Fork the repository and make a branch for the issue.
2. Solve that one issue, with a test that failed before.
3. Open a pull request into `main`. GitHub puts the template in the description: fill in
   every part, and write `Fixes #` with the number of the issue, so it closes by itself.
4. Wait for the two checks, **Uses the PR template** and **No AI co-authors**. They must be
   green before it can be merged. If one is red, its log says what to change.
5. Answer what comes up in the review. The maintainer merges it when all is well.

What a pull request needs:

- Keep each one to one fix or one feature, not several issues together.
- `cargo test` must pass, `cargo clippy --all-targets -- -D warnings` must say
  nothing, and the code is formatted with `cargo fmt`.
- Add tests for what you change: work out decisions and positions in plain
  functions and test those.
- Every `unsafe` block has a `SAFETY` comment that says why it is sound.
- Keep an eye on the RAM: low use is what DeskReplay is for. `capture_test`
  measures the recorder without recording your screen:
  `cargo run --release --bin capture_test -- --source synthetic --no-clip`. Only
  claim numbers you measured, and say on which PC.
- A new library needs a good reason and a licence that fits MIT. Afterwards run
  `python scripts\notices.py` to update the licence notices.
- Comments are short, plain English that says *why*.
- Commit messages start with `feat:`, `fix:`, `docs:`, `test:`, `chore:` or
  `refactor:`, and don't name AI tools as co-authors.
- Never put anything from your own PC (names, files, window titles, what is on
  your screen) into pictures, tests or logs.

## Code of conduct

Please be kind and patient with everyone here. See
[CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md).
