# Privacy

DeskReplay records your screen, so it matters what happens with the recording.
This page says it in plain words.

## In short

- What DeskReplay records stays on your PC, and nothing about you is sent anywhere:
  there is no account, no tracking and no ads.
- It goes online for one thing only: the copy from GitHub looks there for a newer
  version of itself. You can switch that off. The copy from the Microsoft Store
  never goes online.
- It keeps only the last minutes, 2 at first and at most 20, on your disk. Older
  parts are deleted all the time, and the rest when you quit.
- Only what you save becomes a clip. Nobody gets it unless you give it to them.

## What DeskReplay uses

| What | What for | How long it is kept |
|---|---|---|
| The picture of the screen you chose, with everything on it; while a game runs behind other programs, only the game, unless you switch that off | the replay | the last 1 to 20 minutes, as you set it; deleted when DeskReplay quits |
| The sound your PC plays (can be switched off) | the sound of the replay | as above |
| Your microphone, only if you switch it on; off at first | your voice in the replay | as above |
| Your clips | they are what you wanted to keep | until you delete them |
| Which program is in front, and how busy programs keep the graphics chip | to name a clip after the game, put it in the right folder, and choose the graphics chip | in memory, for the length of the replay; then only in the names of your clips |
| The list of games that Windows' Game Bar keeps on your PC | to know what is a game | only read, not kept |
| The keys you press, only while you choose a hotkey on the Hotkeys page | to show the keys you chose | only the hotkey |
| Your choices in the settings | so they stay | until you remove DeskReplay |
| A log of starts, stops and faults. It can name a clip that had a problem, but has no window titles and nothing from your screen | to find out what went wrong | at most two files of about 1 MB |

The replay is in `%LOCALAPPDATA%\DeskReplay\buffer`, a newer version waits in
`update` next to it, and the settings and log are in the folder above them. The copy
from the Microsoft Store keeps them in its own folder, which Windows deletes with the
app, and a portable copy in the `data` folder beside the program. If the PC loses power or DeskReplay
crashes, what was left of the replay is deleted at the next start.

## What goes online

Once an hour, the copy from GitHub fetches a small file from this project's
[releases](https://github.com/Rover1218/DeskReplay/releases), and the new setup if
there is one. It sends nothing but that request. As with every visit to a website,
GitHub sees your IP address, and it sees that DeskReplay is asking; what GitHub does
with that is in [its privacy statement](https://docs.github.com/site-policy/privacy-policies/github-general-privacy-statement).
This project gets nothing from it but how often a file was downloaded in all.

To stop it, switch off **Look for updates** on the About page. Everything else works
the same.

## Keep in mind

- A recording of the screen can hold private things: messages, names, passwords
  you can see. Press Ctrl+Shift+F9 to pause, and look at a clip before you share it.
- If you record other people's voices, such as in a call or a game's voice chat,
  ask them first. In many places the law says so.
- Clips are ordinary files. If your clips folder is copied to a cloud service,
  such as OneDrive, so are your clips. DeskReplay doesn't do that itself.

## What you can do

- **Pause** recording at any time with Ctrl+Shift+F9 or from the icon next to the clock.
- **Delete** clips on the Home page; they go to the Recycle Bin.
- **Switch off** the PC's sound and the microphone on the Sound page, and the look
  for updates on the About page.
- **Remove** DeskReplay in Windows Settings, Apps. Everything in the table above goes
  with it but your saved clips. A portable copy is gone when you quit it and delete its
  folder.

## The Microsoft Store and GitHub

If you get DeskReplay from the Microsoft Store or from GitHub, they handle the
download by their own privacy policies. DeskReplay gets nothing from them about you.

## Questions

[Open an issue](https://github.com/Rover1218/DeskReplay/issues). If this page
changes, the change is here, with its date, in the history of this file.
