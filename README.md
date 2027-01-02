<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/media/logo-dark.png">
    <img src="docs/media/logo-light.png" alt="Rune" width="360">
  </picture>
</p>

<h3 align="center">Records your games, saves the moment that just passed, and edits it. As light as it gets.</h3>

<p align="center"><b>English</b> · <a href="docs/README.ar.md">العربية</a></p>

<p align="center">
  <a href="https://creators.sa/rir0"><img src="docs/media/button-support-en.png" alt="Support us" height="36"></a> &nbsp;
  <a href="https://linktr.ee/serverELE"><img src="docs/media/button-accounts-en.png" alt="Our accounts" height="36"></a> &nbsp;
  <a href="https://discord.gg/ELE"><img src="docs/media/button-discord-en.png" alt="Discord" height="36"></a>
</p>

https://github.com/user-attachments/assets/127f08a9-8902-4fee-a1ba-eb445b878bb5

Rune is a recorder, an instant replay and a full editor for Windows, written in Rust. No libobs, no FFmpeg, no .NET: it talks to Windows and your graphics card directly,
and leaves the rest of the PC to your game.

<p align="center"><img src="docs/media/screens/home-en.webp" alt="The first page: what is recorded now, and the ring that saves it" width="820"></p>

| Library | Editor |
|---|---|
| ![The library, by day and by game](docs/media/screens/library-en.webp) | ![The editor, its tools on the sun's path](docs/media/screens/editor-en.webp) |

| Your edits | It explains itself |
|---|---|
| ![Every edit by days, with what was done to it and whether it is saved](docs/media/screens/edits-en.webp) | ![A light goes from one thing to the next and says what it is](docs/media/screens/tour-en.webp) |

## Why it is light

- **Recording is its own small program.** `RuneRecorder.exe` holds the replay, the hotkeys and the tray icon. The window, the library and the editor are `RuneStudio.exe`, which leaves memory when you close it.
- **Pictures stay on the graphics card.** The screen is taken once per recorded frame, converted and encoded on the card's own video encoder (NVIDIA, AMD or Intel). Nothing is copied through RAM.
- **The replay lives on the disk,** encrypted, not in RAM (RAM is a choice).
- **It sleeps when there is nothing to do.** With *Only record while gaming* on, everything is released when no game is in front.
- **The game goes first.** You get exactly the quality you chose. Only when a game needs the whole graphics card does Rune encode with less effort, and if pictures are still lost, take every other frame; your quality comes back by itself (you can turn this off).
- **Nothing is put into your game**: no file in its folder, no code in its process.

## Measured

On a Core i7-12700K with an RTX 5070, Windows 11, recording the desktop at 2560×1440, 60 fps, H.264 High, with five sound tracks and the replay on the disk (`RuneRecorder.exe --self-test`):

| | |
|---|---|
| CPU | 0.2 to 0.5 % of the whole CPU (4 to 10 % of one core) |
| Graphics card, 3D | 1.3 to 1.7 % |
| Graphics card, video encoder | 14 % at *Best quality* (a separate part of the card) |
| Memory in use | 55 to 90 MB as Task Manager counts it (some 400 MB are reserved, nearly all by the graphics driver) |
| A game that already fills the card (some 225 FPS) | runs about 4 % slower at *Best quality*, about 3 % while Rune holds back (`--self-test --only cost`) |
| Pictures lost | 0 of 602, and 0 of 1,282 in a real game at 100 % of the card |
| Saving a clip | about 0.2 s, bit for bit what was recorded |

With no game in front and *Only record while gaming* on, nothing is captured or encoded. Your numbers depend on your hardware and on how many apps play sound.

## What it does

- **Instant replay** of the last 15 seconds to 20 minutes, a quick clip, and up to three save lengths, each on its own key
- **A crash does not cost you the moment.** If Rune or the PC goes down while you play, the last minutes are saved as a clip at the next start
- **Recording** with pause, and **screenshots**. A recording survives a crash or a power cut
- H.264, HEVC and AV1, up to 4K and 240 fps, HDR
- **Sound**: microphone, game, Discord, other sounds and any app or device, each on its own track, with noise suppression
- **All screens at once**, or the ones you pick: each save makes a clip of every one, in a folder with its name
- **Camera** in a corner or on top of a 9:16 picture
- **Smart Save**: say your own phrase to save, offline
- **Library** by day and by game, with a player
- **Editor**: Simple for a quick cut, Advanced with layers, keyframes, effects, transitions, text and sounds
- **Your edits**: every clip you edited, by days, with what you did to it and whether it is saved. Go on with any of them
- **It explains itself**: a light walks over the first page after you install it, and the question mark on top does it again on any page
- **Auto captions** for every voice, on your own PC, Arabic included
- **Share** to X, TikTok, Instagram and YouTube, a link for Discord, or straight to your phone with a QR code
- 75 languages, and right-to-left done properly

## Install

Download **Rune-Setup.exe** from the [latest release](https://github.com/Y8EUI/Rune/releases/latest) and run it. No administrator rights needed.
Windows may warn about an unknown publisher, because the setup has no Windows certificate: **More info**, then **Run anyway**.

Needs Windows 10 (2004) or newer, 64-bit, and a graphics card with a video encoder. Without one, Rune offers to record on the CPU, at 1080p and 30 fps at most.

| Key | Does |
|---|---|
| `Alt+F8` | Save the replay |
| `Alt+F7` | Start and stop a recording |
| `Alt+F6` | Pause and resume the replay |
| `Alt+F12` | Screenshot |

## Privacy

No account, no telemetry. Rune goes online only to look for an update, to post what you share, to make a Discord link you ask for, and to download the captions engine after you agree. The replay on the disk is encrypted, its key is kept so that only your Windows account can open it, and both are deleted when Rune closes.

## Build

```sh
rustup target add x86_64-pc-windows-gnu   # on Linux, with mingw-w64 and nsis
tools/dist.sh                             # dist/Rune-Setup.exe
```

On Windows: `cargo build --release --target x86_64-pc-windows-msvc`. How it is put together is in [ARCHITECTURE.md](ARCHITECTURE.md).

## Licence

[GPL-2.0-or-later](LICENSE).
Other components are in [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md).
