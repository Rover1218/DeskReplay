<div align="center">

<img src="docs/pictures/logo.png" alt="" width="96">

# DeskReplay

**Instant replay for Windows. One hotkey saves the last minutes of your game or desktop.**

[![Latest release](https://img.shields.io/github/v/release/Rover1218/DeskReplay?label=release&color=2f6fde)](https://github.com/Rover1218/DeskReplay/releases/latest)
[![MIT licence](https://img.shields.io/badge/licence-MIT-2f6fde)](LICENSE)
![Windows 11](https://img.shields.io/badge/Windows-11-2f6fde)

<a href="https://apps.microsoft.com/detail/9PHH07J7Q86C"><img src="https://get.microsoft.com/images/en-us%20dark.svg" width="220" alt="Get it from Microsoft"></a>

### [Download DeskReplay-Setup.exe](https://github.com/Rover1218/DeskReplay/releases/latest/download/DeskReplay-Setup.exe)

Rather not install anything? Take [the portable zip](https://github.com/Rover1218/DeskReplay/releases/latest/download/DeskReplay-portable-x64.zip).

Free and open source, in the Microsoft Store and here.

<img src="docs/pictures/film.webp" alt="A race is won, the hotkey is pressed, and a small badge at the top right says the clip is saved. DeskReplay's window lists it. The same then works on the desktop." width="900">

</div>

DeskReplay sits next to the clock and records your screen and sound, always
keeping only the last few minutes. Something good happened? Press
**Ctrl+Shift+F10**, and it is a clip. Games, the desktop, a browser: it records
whatever is on the screen.

- **Light.** One file of under 3 MB. About 50 MB of RAM and under 1% of the
  processor while recording 1080p at 60 FPS on an NVIDIA chip;
  [more numbers below](#how-much-it-uses).
- **Private.** No account and no tracking. Your recordings stay on your PC; all
  DeskReplay fetches from the internet is a newer version of itself.
- **Out of the way.** Nothing is put into your games. The replay waits on your
  disk, not in RAM, and saving it takes a moment because nothing is encoded twice.

**Contents:** [Install](#install) · [Saving a clip](#saving-a-clip) ·
[Settings](#settings) · [Laptops with two graphics chips](#laptops-with-two-graphics-chips) ·
[How much it uses](#how-much-it-uses) · [Updates](#updates) ·
[Uninstall](#uninstall) · [Your data](#your-data) · [Questions](#questions) ·
[Build it yourself](#build-it-yourself) · [Contributing](#contributing) ·
[Licence](#licence)

## Install

The easiest way is the Microsoft Store: open
[DeskReplay in the Store](https://apps.microsoft.com/detail/9PHH07J7Q86C) and click **Get**
or **Install**. It is free there too, Windows shows no warning, and the Store keeps it up to
date. New versions come out here first and reach the Store once Microsoft has checked them.

Or use the setup file. Pick one of the two: only one copy runs at a time, and each has its
own settings.

<img src="docs/pictures/setup.png" alt="The setup, asking where to save clips, the resolution, frame rate, quality, microphone and whether to start with Windows" width="460" align="right">

1. [Download DeskReplay-Setup.exe](https://github.com/Rover1218/DeskReplay/releases/latest/download/DeskReplay-Setup.exe)
   and open it.
2. Windows may say "Windows protected your PC", because the file isn't signed
   with a paid certificate. Click **More info**, then **Run anyway**.
3. Choose where clips go and how they should look, and click **Install**.

That is all: it records from now on, and starts with Windows unless you switch
that off. It needs no administrator rights and nothing else on the PC.

DeskReplay needs **Windows 11** (64-bit, Intel or AMD processor) and a graphics
chip that can make H.264 video, as nearly every PC with Windows 11 has.

<br clear="right">

### Portable copy

[DeskReplay-portable-x64.zip](https://github.com/Rover1218/DeskReplay/releases/latest/download/DeskReplay-portable-x64.zip)
is the same app without a setup. Unzip it to any folder you can write to, such as one
on a USB stick, and open `DeskReplay.exe` in it. Don't start it from inside the zip.

- Its settings, its log and the replay stay in a `data` folder beside the program. Clips
  go to `Videos\DeskReplay` unless you choose another folder.
- It starts with Windows only if you switch that on.
- It updates itself like the installed one, and stays where it is.
- One DeskReplay runs at a time: quit an installed one before you open this.

The replay is written to `data` all the time, so a fast disk is a better place than a
slow USB stick.

## Saving a clip

![The badge at the top right of a game](docs/pictures/badge.png)

Press **Ctrl+Shift+F10**. A small badge comes in at the top right at once, shows a
picture from the clip when that is written, and goes by itself. Your game stays in
front, and the badge isn't in any clip.

Press it again and the new clip starts where the last one ended, so the same
moment isn't saved twice.

| Keys | What they do |
|---|---|
| Ctrl+Shift+F10 | Save the last 2 minutes (1 to 20, as you choose) |
| Ctrl+Shift+F9 | Pause or resume recording |
| Ctrl+Shift+F8 | Mute the microphone, or switch it back on |

All of them can be changed on the **Hotkeys** page: click a box and press the
keys you want, such as Alt+F10. Left-click the icon next to the clock to open
DeskReplay; right-click it to save, pause or quit.

![DeskReplay's window with the saved clips](docs/pictures/home.png)

**Alt+Tab doesn't spoil a clip.** While a game runs, clips show only the game: open
your browser or a chat, and DeskReplay goes on recording the game behind it. If the
game is minimized there is nothing to see of it, so recording waits and carries on
when you are back; the time between isn't in the clip. Sound from other programs is
recorded as before. To clip what you do beside a game, switch off **Stay on the game**
on the **Video** page.

Clips are ordinary MP4 files, named after the game and sorted into a folder for
each game. Everything else goes in a folder called Desktop.

## Settings

| | |
|---|---|
| ![Video settings](docs/pictures/video.png) | ![Sound settings](docs/pictures/sound.png) |
| ![Hotkeys](docs/pictures/hotkeys.png) | ![Saving settings](docs/pictures/saving.png) |

- **Video:** the screen, 720p to the screen's own resolution, 30 or 60 FPS,
  quality, with or without the mouse pointer, and whether clips stay on the game.
- **Sound:** what the PC plays, and your microphone if you switch it on, each
  with its own volume. **Reduce background noise** takes fans, hum and typing
  out of the microphone.
- **Saving:** the length of the replay, where clips go and what they are called,
  the badge, the sound, and starting with Windows.

The window follows Windows' dark or light mode and accent colour.

## Laptops with two graphics chips

On many laptops a built-in chip shows the desktop and a faster one runs the
games. Some recorders only see the games there. DeskReplay records both, and
picks the chip by itself: the built-in one on the desktop, so the fast one can
sleep and save battery, and the fast one while a game runs. The replay carries on
across the change. You can also choose one chip yourself on the **Video** page.

## How much it uses

Measured on one laptop (Core i5-12450H, Intel UHD Graphics, GeForce RTX 3060
Laptop, Windows 11), while recording the screen and the PC's sound at High
quality:

| Chip and picture | RAM | Processor, of the whole PC |
|---|---|---|
| NVIDIA, 1080p 60 FPS | about 50 MB | 0.4–0.9% |
| NVIDIA, 720p 30 FPS | about 50 MB | 0.4–0.5% |
| Intel, 1080p 60 FPS | about 140 MB | 1.0–1.7% |
| Intel, 720p 30 FPS | about 115 MB | 0.5–1.0% |

Most of the RAM on the Intel chip is Intel's own video encoder. The microphone's
noise reduction adds about 2% of one processor core. On the disk, the replay
writes at most about 2.5 MB a second at 1080p 60 FPS High; a 2-minute clip is up
to about 290 MB.

What it costs a game in FPS has not been measured yet. AMD graphics should work,
because nothing in DeskReplay is made for one brand, but there was no AMD PC to
try it on. [Tell us](https://github.com/Rover1218/DeskReplay/issues) how it does
on yours.

## Updates

Every hour DeskReplay looks on GitHub for a newer version and fetches it, but not
while a game fills the screen. Then **Update to …** shows in its window and in the
menu of its icon. Click it, and a few seconds later the new version is recording.
Your settings and clips stay, and nothing is installed without that click. A portable
copy is renewed right in its folder.

Every update is signed with this project's own key, and DeskReplay refuses anything
else. You can switch the looking off on the **About** page, or look right away. The
copy from the Microsoft Store doesn't look: the Store updates it.

## Uninstall

**Windows Settings, Apps, Installed apps, DeskReplay, Uninstall.** The settings
and the replay go with it. Your saved clips stay where they are.

A portable copy: switch off **Start with Windows** if you had it on, quit DeskReplay
from its icon, and delete its folder.

## Your data

Nothing about you, your PC or your clips is sent anywhere. The whole
[privacy page](PRIVACY.md) is short.

| What | Where |
|---|---|
| Your clips, until you delete them | `Videos\DeskReplay`, or the folder you chose |
| The replay: only the last minutes, deleted when DeskReplay quits | `%LOCALAPPDATA%\DeskReplay\buffer` |
| Settings | `%LOCALAPPDATA%\DeskReplay\settings.json` |
| A short log for finding faults, without window titles | `%LOCALAPPDATA%\DeskReplay\log.txt` |
| A newer version, until you install it | `%LOCALAPPDATA%\DeskReplay\update` |

A portable copy has its `data` folder in place of `%LOCALAPPDATA%\DeskReplay`.

Remember that it records your whole screen, also messages and passwords you can
see there. Pause it when you don't want that, and look at a clip before you
share it.

## Questions

**My hotkey doesn't work.** Another program may hold the same keys; NVIDIA's
overlay uses Alt+F10, for example. The Hotkeys page says so. Pick other keys, or
change them in the other program.

**Task Manager says DeskReplay uses 10% or more of my graphics chip.** That is the
chip's video encoder ("Video Encode" on the Performance page), a part of its own that
games don't draw with. Of the part that draws, "3D", DeskReplay used 2% or less. On the
laptop above, with the NVIDIA chip at work as in a game, the encoder was 11% busy at
1080p 60 FPS, 6% at 1080p 30 FPS and 3% at 720p 30 FPS. While the chip has little to do
it runs slower, so the same work shows as more. A lower frame rate or resolution on the
Video page brings it down.

**Task Manager shows DeskReplay twice.** The small one, with about 0.1 MB, only waits: if
DeskReplay ever crashes, for example because the PC ran out of memory, it starts it again
within seconds. It goes when you quit DeskReplay.

**Is it safe with anti-cheat?** DeskReplay doesn't touch games: it puts nothing
into them, doesn't read their memory and doesn't hook them. It uses Windows' own
screen capture. No one but the game's maker can promise more than that.

**A film or series is black in the clip.** Those are protected, and Windows
leaves them out of every recording. DeskReplay doesn't try to get around that.

**The badge doesn't show over my game.** Some games take the screen for
themselves in "exclusive full screen". Choose "borderless" in the game. The clip
is saved either way.

**HDR looks washed out.** DeskReplay doesn't handle HDR yet.

**Can it record two screens?** One at a time; choose which on the Video page.

**Something is wrong.**
[Open an issue](https://github.com/Rover1218/DeskReplay/issues) and say what you
did, what happened, and your DeskReplay and Windows versions. The **About** page
shows DeskReplay's version, and **This PC** the graphics chips it found.

## Build it yourself

You need [Rust](https://rustup.rs) with the Visual Studio C++ build tools.

```powershell
git clone https://github.com/Rover1218/DeskReplay
cd DeskReplay
cargo test
cargo build --release
```

`target\release\deskreplay.exe` is the app. Renamed to `DeskReplay-Setup.exe` it
is the setup, and with a file called `portable.txt` beside it, a portable copy. How it works inside, and why, is in
[docs/how-it-works.md](docs/how-it-works.md).

## Contributing

Want to help? Thank you! Here is how it works:

1. Pick an [open issue](https://github.com/Rover1218/DeskReplay/issues), or
   [open one](https://github.com/Rover1218/DeskReplay/issues/new/choose) first if yours
   isn't there. New ones come in as people try DeskReplay on their PCs.
2. Say in the issue that you are working on it, so nobody does it twice.
3. Solve it, and open a pull request that names it (`Fixes #123`). **Keep it small: one
   fix or one feature per pull request.**
4. Fill in the pull request template, and follow [CONTRIBUTING.md](CONTRIBUTING.md). Two
   checks look at the template and the commit messages; after that it is read, tried and
   merged if all is well.

No code to give? Telling how DeskReplay runs on your PC helps as well, above all with AMD
graphics.

## Licence

[MIT](LICENSE). The noise reduction is RNNoise, by way of
[nnnoiseless](https://github.com/jneem/nnnoiseless), and parts of the encoders are based
on [SlimFrames](https://github.com/AgentNoobff/SlimFrames). Their licences and those of
the other libraries are in [THIRD-PARTY-NOTICES.txt](THIRD-PARTY-NOTICES.txt).

DeskReplay isn't made by or connected with Microsoft, NVIDIA, Intel or AMD. The
pictures here show the app itself with made-up clips; the race is a made-up game.
