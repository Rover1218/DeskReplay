# Security policy

## Supported versions

Only the latest version of DeskReplay gets fixes, on GitHub and in the Microsoft
Store. The copy from GitHub looks for updates every hour and installs one when you
click; the Store updates its own. Please check that a problem is still there in the
[latest release](https://github.com/Rover1218/DeskReplay/releases/latest).

## Reporting a problem

Please **don't** open a public issue for a security problem.

Report it privately instead:
[Security → Report a vulnerability](https://github.com/Rover1218/DeskReplay/security/advisories/new).
Only the maintainer can see it.

Please include:

- what the problem is and what someone could do with it;
- the steps to show it, and the DeskReplay and Windows versions;
- how you installed DeskReplay (setup, portable zip or the Microsoft Store).

You'll get a reply as soon as possible. Once a fix is out, the report can be made
public, with credit to you if you'd like.

## Good to know

- DeskReplay never asks for administrator rights, and puts nothing into other
  programs.
- All it fetches from the internet is updates, over HTTPS from this project's
  releases. Each is signed (ECDSA P-256) with a key that isn't on GitHub, and its
  version, size and SHA-256 are part of what is signed. DeskReplay checks that when
  it fetches an update and again before it starts one, and never takes a version
  that isn't newer than the one running. The rules are in
  [src/update.rs](src/update.rs).
- The setup and the portable copy aren't signed with a certificate. Get them only from
  this project's [releases](https://github.com/Rover1218/DeskReplay/releases); each
  release gives the files' SHA-256, which `Get-FileHash DeskReplay-Setup.exe` shows too.
- The replay and the clips are ordinary files that other programs run by you can
  read. What is kept, and for how long, is in [PRIVACY.md](PRIVACY.md).
