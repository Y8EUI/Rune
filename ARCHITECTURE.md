# How Rune is built

Rust on Windows's own APIs. It began as a rewrite of Kairos by BasilForge (C#/.NET, libobs, FFmpeg; GPL-2.0-or-later). No libobs, no FFmpeg, no .NET, no Electron.

## The one rule
**The user must never notice Rune while a heavy game runs.** Budget for `RuneRecorder.exe` while recording 1440p60:
under 1 % of the whole CPU (8 cores), under 40 MB private memory, under 1 % of the 3D engine, no polling loop faster than
needed, no thread that wakes for nothing. While nothing records: 0 % CPU, no D3D device, no audio client, under 8 MB.
Whatever is not recording lives in `RuneStudio.exe`, which exists only while its window is open.

## Programs
| Program | Crate | What |
|---|---|---|
| `RuneRecorder.exe` | `engine` | Tray icon, hotkeys, capture, replay, recording, screenshots, trophies watcher, vibrance, Smart Save. Starts with Windows. |
| `RuneStudio.exe` | `app` | The window: status, library, player, editor, sharing, settings. `--page <id>`, `--edit <file>`, `--share <file>`, and hidden worker modes (`--captions-worker`). Its process ends when closed. |

They share the settings file (`core::settings`) and talk over a pipe, one JSON line each way (`core::ipc`, `win::pipe`).

## Crates and who depends on whom
- `core` no Windows at all; tested on Linux (`cargo test -p rune-core --target x86_64-unknown-linux-gnu`): settings, texts, ipc,
  `mp4` (mux/demux), `ring`, `names`, `games`, `keys`, `quality`, `library`, `edit` (the editor's model), `share_plan`, `captions` text rules
- `win` small Windows helpers · `media` Direct3D 11 + Media Foundation: encode, decode, convert, resample
- `voice` Smart Save's DSP and matching (`measure.rs`: the learned measure and each phrase's own line, from `assets/models/phrase.bin`) · `gaming` vibrance, Steam achievements (read only) and trophies
- `share` preparing files, phone server, Streamable, posting through WebView2 · `captions` the speech engine
- `uikit` the window toolkit (Direct2D/DirectWrite, immediate mode, right-to-left) · `editor` compositor, export and the editor's UI
- `app` the pages · `engine` the recorder

## Time, pictures, sound
- One clock: `win::now()`, QPC in 100 ns `Ticks`.
- Pictures: DXGI desktop duplication of the game's/chosen screen (nothing is injected into a game), Windows.Graphics.Capture for
  window mode. Paced: take the newest picture once per output frame, never more. GPU only: BGRA → NV12/P010 with
  the D3D11 video processor (scaling too) → the card's encoder: NVENC directly on NVIDIA (`media::nvenc`), else, and whenever that
  fails, its MFT through Media Foundation (async, D3D-aware). No picture ever goes through system memory (screenshots apart).
- Under pressure (`engine/lag.rs`, `Ease`): the card full for 15 s, or pictures lost, and the encoder is reconfigured to its fastest way in the same session; pictures still lost, and the screen is copied for every other picture only. The file's rate, size and track stay as they are, and the steps go back by themselves. Nothing falls back to the CPU by itself: the user chooses it.
- Sound: WASAPI event-driven capture. Process loopback for the game, Discord and app rows. 48 kHz stereo f32 inside, AAC per track.
- Replay: encoded packets in a ring file on disk (AES-128-CTR, unbuffered 1 MB writes) or in RAM. Beside the file lie an index (one line a block, with a checksum) and a note with the key, sealed by DPAPI; a normal end deletes all three, and after a crash `engine/recover.rs` makes a clip of them at the next start. A save remuxes, never re-encodes.
- Files: our own MP4 muxer. Recordings are written as hybrid MP4 (fragments, then a normal index at the end), so a crash loses nothing.

## House rules for the code
- Rust 2024, the `windows` crate 0.101 (feature list in the root Cargo.toml; add there only when missing), few and small dependencies.
- Short, plain code. One comment where the reason is not obvious; doc comments say what, not history. No dead code, no TODO left behind.
- Errors: `windows::core::Result` or a small error type; never `unwrap` on something the PC can refuse. The engine must survive a lost device, an unplugged headset, a full disk, a sleeping PC, a resolution change.
- Every word shown comes from `core::text` (`t`, `tf`, `count`); one file per language in `assets/lang`, English built in, the others read when chosen. A new key goes in every file (a test in `core::text` says which lacks it); the setup's words are in `installer/words.json` (`tools/installer-words.py` makes the NSIS file of them).
- Paths only from `core::paths`. Assets: `core::paths::asset("sounds/ding.wav")`.
- Tests for logic live beside it. Windows-only tests must run under Wine or say why not (`#[ignore = "..."]`).

## Development on Linux
`cargo check -p <crate>` (target `x86_64-pc-windows-gnu` by default); `cargo run -p ...` and `cargo test -p ...` run under Wine on a
virtual screen (`tools/wine-run.sh`). `RUNE_ASSETS=Z:\\path\\to\\assets`, `RUNE_DATA=<own folder>`, `RUNE_PIPE=<own name>`
keep test runs apart. Wine has no hardware encoder, desktop duplication or process loopback.
