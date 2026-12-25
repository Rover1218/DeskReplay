# How DeskReplay works

For people who want to change the code, or know why it is the way it is. One
program file, written in Rust, that uses only what Windows brings along. It is the
app, its setup and its uninstaller.

```
screen  -> graphics chip: copy, resize, convert -> H.264 encoder --+
                                                                   +-> 10-second files -> MP4
PC sound (+ microphone) -> one clock, mixed     -> AAC encoder   --+      on the disk    on the hotkey
```

## Rules it keeps

- No raw video in RAM. Pictures stay on the graphics chip; only the encoded video,
  which is small, passes through RAM on its way to the disk.
- Saving a clip never encodes again. The packets on the disk are copied into an MP4.
- Nothing is put into games or other programs, and protected video stays black.
- It goes online only for its own updates, in a process of their own, and the Store's
  copy not even for that.
- Recording never stops without a word: the icon and a badge say so.

## Recording

**Screen.** Windows Graphics Capture of one monitor. When nothing moves, Windows
gives no new pictures, so the last one is repeated once a second. `pacer.rs` picks
frames so that the average matches the chosen rate, even when the screen's own rate
is no multiple of it. Desktop Duplication is there as a second way, for PCs where it
works better; it has no mouse pointer, and Windows refuses it on laptops where a
program is set to run on the faster chip.

**Staying on the game.** While another program is in front of a full-screen game, the
capture of the screen is closed and one of the game's own window is opened instead
(`win/behind.rs`), also with Windows Graphics Capture and from outside the game. A
minimized window has no pictures. Then nothing is recorded, no sound either, and
`focus.rs` takes that time out: later pictures and sound go on the tape right after the
earlier ones. The app's window and icon say that it waits. The game is let go of when its
program ends or it has had no window for 10 seconds. Browsers never count as a game here.

When Windows says that the screens changed, which games in full screen cause on every
Alt+Tab, recording goes on if the recorded screen is still the same, and only its
pictures are asked for again. Else it starts afresh, without the replay so far.

**Video.** H.264 by the graphics chip, through Media Foundation. A full picture
(keyframe) once a second and no B-frames, so that a clip can start at any second
without encoding. The bitrate follows the picture's size, the frame rate and the
quality; 1080p at 60 FPS is 20 Mbit/s at High.

**Sound.** WASAPI loopback of what the PC plays, and a microphone if wanted, at
48 kHz stereo in AAC. Windows sends nothing while nothing plays, so `audio_clock.rs`
fills the gaps with silence and keeps the sound on the same clock (QPC) as the
picture, with a stretch too small to hear. `voice.rs` takes noise out of the
microphone with RNNoise, 10 ms at a time.

**Buffer.** 10-second files in `%LOCALAPPDATA%\DeskReplay\buffer`. Each packet has
its length, time, kind and a checksum, so an end that was cut off is seen and left
out. The oldest file goes when the replay is longer than asked for. Quitting
deletes the buffer, and so does the next start after a crash.

**Saving.** The badge comes at the key press and changes when the clip is there.
`clip.rs` finds the keyframe at or just before the wanted start, so a
clip can be up to a second longer, and `mp4.rs` writes the file under a temporary
name and renames it when it is whole. Afterwards the app opens the clip the way a
player would (`win/verify.rs`) and says so if something is wrong with it. Recording
goes on all the time. The app remembers where the last clip ended, and the next one
starts at the keyframe there, if that is later than the replay length asks for. If
less than 2 seconds are new, it says "Already saved" instead. If a save fails, its part
can be saved again.

## After a crash

The app has a watcher (`app/watcher.rs`): the same program once more, started with
`--watch`, which sleeps until the app ends. It takes about 0.1 MB of RAM. If the app ended
with one of Windows' fault codes and had not quit, the watcher starts it again in the tray,
after 1 second, then 10, 60 and 300 if it keeps crashing within ten minutes. After the
fifth crash in a row it stays off and says so. An app that somebody ended, in Task Manager
for example, stays off too. The rules are in `comeback.rs`.

A recording that was paused and a microphone that was muted stay so after a crash: the app
notes both in `running`, the file that also tells that it has not quit.

## Two graphics chips

On many laptops one chip shows the desktop and another runs the games. **Automatic**
records on the desktop's chip while no game runs, so the other can sleep. Every 2
seconds it reads how busy other programs keep the game chip, from the counters Task
Manager shows:

- 10% or more for 5 seconds means a game, and recording moves to that chip;
- under 3% for 60 seconds moves it back.

The new chip starts before the old one stops. A clip over the change takes each
stretch until the next one's first keyframe, and each keyframe carries its own
encoder's settings (SPS and PPS), so nothing is encoded again. The picture stands
still for 0.2–0.3 seconds there. If the new chip gives no picture within 4 seconds,
recording stays where it was, and the next try waits longer each time.

The rules are in `auto.rs` and the first choice in `plan.rs`, both without any call
to Windows, so they are easy to test.

## Which game a clip belongs to

Once a second `timeline.rs` notes the program in front. If games were in front for at
least half of the replay since the last clip, the clip goes to the one in front the longest; otherwise to
the game in front now, if there is one; otherwise to `Desktop`. A program is a game if
Windows' Game Bar knows it as one, or if it kept the game chip drawing while a game was
running by the measure above. Apps from the Store (UWP) count as the desktop.

## The window

It looks like WinUI 3 but isn't: that needs Microsoft's Windows App Runtime in RAM, and
low RAM is the point of this app. So the colours, shapes, sizes and behaviour are drawn
with what Windows has (`theme.rs`, `look.rs`, `scene.rs`, `paint.rs` and the controls
next to them). The window is made when it is opened and gone when it is closed. It is
drawn for the main screen's scale; a screen with another scale may show it a little soft.

A hotkey box puts a low-level keyboard hook on DeskReplay's own thread, only while the
box is listening. That is how keys another program already holds can be chosen.

## The setup

A copy of the program with "setup" in its name opens the setup window. It installs for
one person without administrator rights, in `%LOCALAPPDATA%\Programs\DeskReplay`. An
update asks the running app to quit, which finishes a clip first, and starts the new
one; if it fails, the old one is started again. `--silent` does it without a window and
with the same defaults, `--uninstall` removes the app, and neither touches clips.

The Microsoft Store's copy is the same file in an MSIX package (`package/store`, made by
`scripts/store.ps1`). What differs is in `store.rs`: its own data folder, Windows'
startup task in place of a registry entry, and asking Windows once to leave out the
yellow frame around a recorded screen.

A copy with `portable.txt` beside it is a portable one (`app/portable.rs`). It keeps
everything in a `data` folder there, never installs itself, and asks the setup's
questions once, at its first start.

## Updates

Half a minute after the start and then every hour, unless a program fills the screen, the
copy from GitHub starts itself once more with `--look-for-update`. That helper fetches
`update.json` from the newest release and, if it speaks of a higher version, the setup;
it leaves both in `update` next to the settings and ends. So Windows' network parts never
load in the process that records, and cost it no RAM.

`update.json` holds the version, the size and SHA-256 of the setup, and a signature over
the three (ECDSA P-256). The public half of the key is in `res/update-key.txt` and so in
the program; the private half is nowhere near GitHub. The rules are in `update.rs`,
without any network, and the rest is in `app/update.rs`. The app checks the signature and
the file itself, again when the person clicks **Update**, and keeps the file from being
changed while it starts. From there it is an ordinary `--silent` setup. For a portable
copy it is `--renew-portable` with that copy's path instead: the new program waits until
the old one has quit and takes its place in the same folder. If that fails, the old one
stays and is started again. The next start says how it went and tidies up.

`scripts/release.ps1` makes a release: it builds once, for the Store's package, the
setup and the portable zip alike, signs the offer, and puts the files on GitHub at the
same time.

## Where things are

| Files | What they do |
|---|---|
| `src/*.rs` | Rules and file formats, nearly all without Windows: settings, plan, chips, buffer, clips, MP4, sound mixing, noise, names |
| `src/win/` | Everything that talks to Windows to record: capture, graphics chip, encoder, sound, detection, checking a clip |
| `src/app/` | The app: tray icon, engine that keeps the recording running, window, badge, setup |
| `src/bin/capture_test.rs` | Records and measures RAM, processor use and timing |
| `src/bin/` (others) | Small tools: what is found on a PC, what each start-up step costs in RAM, a made-up game load |
| `tests/` | Buffer and clips from end to end, with made-up packets |
| `scripts/` | Releases and their signature, the pictures, the film, the Store's package and logos, the licence notices |

## Measured

On one laptop: Core i5-12450H, Intel UHD Graphics, GeForce RTX 3060 Laptop, 16 GB,
1920×1080 at 144 Hz, Windows 11 build 26300. 64 runs of 17 seconds in December 2026 with
`capture_test`, which uses the app's recorder. The whole app needs about 10 MB more.

| Chip | Picture | Processor, of the whole PC | RAM | Chip's video engine |
|---|---|---|---|---|
| Intel | 720p 30 FPS | 0.5–1.0% | 104–105 MB | 9–16% |
| Intel | 720p 60 FPS | 1.1–1.6% | 104–107 MB | 17–25% |
| Intel | 1080p 30 FPS | 0.7–0.9% | 129–131 MB | 16–18% |
| Intel | 1080p 60 FPS | 1.0–1.7% | 130–134 MB | 23–34% |
| Intel | 1440p 60 FPS * | 1.8–2.2% | 213–219 MB | 42–43% |
| NVIDIA | 720p 30 FPS | 0.4–0.5% | 40 MB | 7–9% |
| NVIDIA | 720p 60 FPS | 0.5–0.8% | 40 MB | 10–17% |
| NVIDIA | 1080p 30 FPS | 0.5–0.7% | 40 MB | 17–19% |
| NVIDIA | 1080p 60 FPS | 0.4–0.9% | 40 MB | 28–39% |
| NVIDIA | 1440p 60 FPS * | 0.5–0.8% | 54–59 MB | 52–53% |

\* Made-up pictures, because the screen is 1080p; they need some RAM of their own.

- The video engine was measured with the chip otherwise idle, when it runs slowly. With a
  load that brought NVIDIA to 1980 MHz, as a game does, the final program's "Video Encode"
  was 3% at 720p 30 FPS, 6% at 1080p 30 FPS and 11% at 1080p 60 FPS. Its share of "3D",
  which games draw with, was 1–2% on the idle chip and under 1% with the load.
- RAM is what is really in RAM, soon after a start. Windows takes back what lies unused:
  one copy on Intel at 720p 30 FPS stood at 49 MB after ten minutes. The *private*
  memory that some tools show is higher, 112–133 MB on NVIDIA and 190–199 MB on Intel at
  1080p 60 FPS, because the drivers set much aside without using it.
- Quality changes what goes to the disk, not RAM or processor use: at 1080p 60 FPS about
  1.0, 1.5 and 2.5 MB a second for Low, Medium and High, with a picture that moves all
  the time.
- Noise reduction costs about 1.8% of one processor core. Fans came out 20–39 dB quieter,
  hum 16–33 dB and typing 10–14 dB, and a voice stayed within 0.4 dB.

**Not measured or tried yet:** what it costs a game in FPS, how it does when a game uses
all of the chip, AMD graphics, a run of several hours, and how far apart picture and
sound are in a flash-and-beep test.

## Not there yet

- A setup file signed with a certificate, so that Windows doesn't warn about it.
- Saving what was left in the buffer after a crash.
- HDR, HEVC and AV1, more than one screen, separate sound tracks.
