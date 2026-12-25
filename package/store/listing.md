# What to fill in at the Microsoft Store

Two things come first:

1. The GitHub page must be public, because the Store asks for the address of the
   privacy page there. It is, since 18 December 2026.
2. In Partner Center, **Apps and games, New product, MSIX or PWA app**, reserve the
   name **DeskReplay**. Then open **Product identity** and compare it with `Identity`
   in [AppxManifest.xml](AppxManifest.xml): the name must be `Rover1218.DeskReplay`
   and the publisher the same `CN=…`. If something differs, change it there and run
   `scripts\store.ps1` again.

Then click **Start submission**. The page names below are the ones there. Copy the
texts as they are.

## Pricing and availability

Set **Base price** to **Free**, and leave everything else as it is.

## Properties

- **Category**: Photo + video
- **Second category**: Utilities + tools
- **Personal information**: Yes. Nothing leaves the PC, but the app records the
  screen, sound and, if switched on, the microphone.
- **Privacy policy**: https://github.com/Rover1218/DeskReplay/blob/main/PRIVACY.md
- **Website**: https://github.com/Rover1218/DeskReplay
- **Support contact**: https://github.com/Rover1218/DeskReplay/issues
- **Product declarations**: untick "Windows can include this product's data in
  automatic backups to OneDrive". The replay of the screen belongs on the PC only.
  Untick "record and broadcast clips of this product" too: it is for games only.
  Leave the others as they are.
- **System requirements**: only **Graphics**, under Minimum:
  `Graphics chip with a hardware H.264 encoder`

## Age ratings

It is an app, not a game. Answer truthfully; these are the facts:

- no violence, sex, drugs, gambling or bad language
- no chat or sharing between users, no purchases
- it doesn't find out or share where the user is
- it never connects to the internet (the Store updates it)

## Packages

Upload `dist\DeskReplay-Store-<version>.msix`. Device family: only Windows 10/11
Desktop. The package itself asks for Windows 11.

## Store listing: English (United States)

### Description

```text
Something good just happened on your screen? Press one hotkey, and the last minutes are saved as a clip.

DeskReplay sits next to the clock and records your screen and sound, always keeping only the last few minutes. Press Ctrl+Shift+F10, and they become an ordinary MP4 video. It works in games, on the desktop, in a browser, in any app.

WHAT IT DOES
• Saves the last 2 minutes, or 1 to 20 as you choose
• Records what the PC plays and, if you switch it on, your microphone, with less background noise
• Stays on your game: Alt+Tab to a chat or browser, and clips still show only the game
• Shows a small badge with a picture when a clip is saved
• Sorts clips into a folder for each game, and one for the desktop
• Records at up to your screen's own resolution, at 30 or 60 FPS
• Lets you choose the hotkeys, the quality and the folder

LIGHT
The replay waits on your disk, not in RAM, and your graphics chip makes the video. Saving a clip takes a moment, because nothing is encoded twice. On laptops with two graphics chips, DeskReplay uses the built-in one on the desktop and the fast one while a game runs.

PRIVATE
No account, no ads, no tracking. DeskReplay sends nothing anywhere: your replay and your clips stay on your PC. Only the last minutes are kept, and they are deleted when you quit. The microphone is off until you switch it on. Ctrl+Shift+F9 pauses recording at any time.

GOOD TO KNOW
• For Windows 11, with a graphics chip that can make H.264 video
• It records one screen at a time
• Protected films and series stay black in clips
• HDR is not supported yet
• DeskReplay puts nothing into your games
• At the first start, Windows asks whether DeskReplay may hide the yellow frame around a recorded screen. Choose Yes, or the frame stays
• To remove it: Windows Settings, Apps, Installed apps, DeskReplay, Uninstall. Your clips stay
• DeskReplay isn't made by or connected with Microsoft or any maker of games or graphics chips
```

### Short description

```text
Instant replay for your games and desktop. One hotkey saves the last minutes of your screen and sound as a clip. Light on RAM, no account, and nothing leaves your PC.
```

### What's new in this version

Leave it empty the first time. For 1.0.4, if 1.0.3 is not in the Store yet:

```text
Clips stay on your game: Alt+Tab to a browser or a chat, and only the game is recorded. If the game is minimized, recording waits until you are back.

Alt+Tab no longer deletes the replay of games in full screen.

The badge and the sound now come the moment you press the key.

Fixed a crash that could stop recording when a game started.

A new clip now starts where the last one ended, so saving twice in a row no longer gives you the same minutes twice.

A soft new sound when a clip is saved. You can switch it off in the settings.

If DeskReplay ever crashes, it now starts again by itself. Paused recording and a muted microphone stay so, and what is left of the old replay is deleted at every start.
```

If 1.0.3 is in the Store already, only the first three.

### Product features (one per box)

```text
Save the last 1 to 20 minutes with one hotkey
Works in games, on the desktop and in any app
Records PC sound and, if you like, your microphone
Takes fans, hum and typing out of the microphone
A small badge with a picture when a clip is saved
A folder for each game
Up to your screen's own resolution, at 30 or 60 FPS
Picks the right chip on laptops with two graphics chips
The replay waits on the disk, not in RAM
No account, and nothing leaves your PC
```

### Screenshots (Desktop)

All six from `dist\store-pictures` whose names begin with a number, in order. Captions:

1. `A small badge says the clip is saved`
2. `Your clips, and the last 2 minutes one click away`
3. `Resolution, frame rate and quality`
4. `PC sound and microphone, with less background noise`
5. `Choose your own hotkeys`
6. `How much is kept, and where clips go`

### Trailer

- **Video**: `dist\film.mp4`
- **Thumbnail**: `dist\film-thumbnail.png`
- **Title**: `DeskReplay in 20 seconds`
- **16:9 Super hero art**, under Store logos: `dist\store-pictures\trailer-art.png`.
  Without it, the trailer isn't shown at the top of the page.

Leave the other logos empty. The Store takes them from the package.

### Search terms (one per box)

```text
instant replay
screen recorder
game clips
clip
record gameplay
record desktop
capture
```

### Copyright

```text
© 2026 Rover1218. MIT licence.
```

## Submission options

### Notes for certification

```text
No account, sign-in or internet connection is needed.

Starting: at the first start the app asks where to save clips, the resolution, frame rate, quality, microphone (off) and whether to start with Windows. Click "Start recording". The window opens, and an icon appears in the notification area: left-click it for the window, right-click it for the menu with Quit. From then on the app keeps the last 2 minutes of the main screen and the PC's sound.

Saving a clip: wait some seconds, press Ctrl+Shift+F10 or click "Save last 2 min" on Home. A small badge at the top right says the clip is saved, and Home lists it. Clips are MP4 files in the user's Videos folder, in "DeskReplay", unless another folder is chosen.

Yellow frame: the app declares graphicsCaptureWithoutBorder and asks for it once through Windows' own dialog. If it is refused, recording works the same and Windows shows its frame. It can be changed in Windows Settings, Privacy & security, Screenshot borders.

The user always knows about the recording: they start it in the first window, the icon in the notification area shows a red dot while recording and grey while paused, and Home says what is recorded. Ctrl+Shift+F9, the icon's menu and Home pause it. Nothing is sent anywhere, and this copy never goes online.

Microphone: off until the user switches it on.

Graphics chip: recording needs a hardware H.264 encoder. On a virtual machine without one, the app says "Not recording right now" and why; please test on a real PC.

Starting with Windows: uses the startupTask in the manifest, which is off until the user clicks "Start recording" with that switch on. It can be switched off in the app under Saving, and in Windows Settings, Apps, Startup.

Files: the settings, a short log and the replay are in the package's own local folder and go away with the app. Clips are the user's own files and stay. Updates come only from the Store: the program can look for updates on GitHub, but only in the copy people install from there. It knows from its package that it came from the Store, and then that code never runs and the app shows no update controls.
```

### Restricted capabilities: runFullTrust

```text
DeskReplay is a Win32 desktop app written in Rust and packaged as MSIX, so it needs full trust to run at all. It uses it to record the screen the user chose and the PC's sound with Windows' own capture and Media Foundation encoders, for global hotkeys, for its icon in the notification area and the small badge, to see which program is in front so that a clip gets the right name and folder, and to write clips to the folder the user picks. It never asks for administrator rights and puts nothing into other programs.
```

## Afterwards

Click **Submit for certification**. Microsoft answers by mail, as a rule within a few
days. When the page is live, its link can go into the README.

For a new version, run `scripts\release.ps1 -Version 1.0.1` and upload the new package in
an update of the submission.
