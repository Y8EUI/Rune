# Third-party notices

Rune is based on [Kairos](https://github.com/BasilForge/Kairos) by BasilForge: it began as a rewrite of it in Rust, and carries over words, artwork and rules of it.
Its source code is licensed under the GNU General Public License, version 2 or (at your option) any later version, like that of Kairos. See [LICENSE](LICENSE).

It records, encodes and plays with the parts of Windows itself (Direct3D 11, Direct2D, DirectWrite, Media Foundation, WASAPI);
libobs, FFmpeg, .NET and ONNX Runtime are not used and not shipped.

The Rust packages compiled into the programs, with their licences, are listed in `licenses/rust-crates.txt` (made by `tools/licenses.sh`).

Smart Save uses these models; the first two rows unmodified, the last one made for this program:

| Component | Files | License | Source |
|---|---|---|---|
| openWakeWord feature models | `models/melspectrogram.onnx`, `models/embedding_model.onnx` | Apache-2.0; the embedding model is a re-implementation of Google's `speech_embedding` TF Hub module (Apache-2.0) | <https://github.com/dscripka/openWakeWord>, release v0.5.1 |
| Silero VAD | `models/silero_vad.onnx` | MIT | <https://github.com/snakers4/silero-vad> (as packaged in openWakeWord v0.5.1) |
| Phrase measure | `models/phrase.bin` | [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/). A layer of weights and a bank of number sequences, derived from the recordings named beside it: changed, and no recording can be heard from them | Arabic Speech Commands Dataset by A. Ghandoura, F. Hjabo and O. Al Dakkak (CC BY 4.0, words and background noise), <https://github.com/abdulkaderghandoura/arabic-speech-commands-dataset>; from <https://github.com/microsoft/MS-SNSD>: "Noisy speech database for training speech enhancement algorithms and TTS models" (its 56 speakers) by C. Valentini-Botinhao, University of Edinburgh, CSTR, 2017 ([CC BY 4.0](https://creativecommons.org/licenses/by/4.0/), <https://doi.org/10.7488/ds/2117>), noise from Freesound (CC0) and from DEMAND (CC BY-SA 3.0, <https://zenodo.org/record/1227121>) |

Posting to sites opens each site's own page on the Edge WebView2 runtime that comes with Windows, through `WebView2Loader.dll` (Microsoft WebView2 SDK, BSD-3-Clause, `licenses/WebView2-SDK-LICENSE.txt`). Sign-ins stay on the PC. A Discord link you ask for is uploaded to Streamable directly.

Auto captions in the editor use the files below. Rune downloads them from its own repository (the release `captions-1`), where they lie
as their makers released them; the sources named are where they come from.

| Component | Files | License | Source |
|---|---|---|---|
| CrispASR 0.8.55 (built on whisper.cpp) and ggml, its own Windows build with the Vulkan backend | `crispasr.dll`, `ggml.dll`, `ggml-base.dll`, `ggml-cpu.dll`, `ggml-vulkan.dll`, with its `LICENSE` and `THIRD_PARTY_NOTICES.txt` beside them: not in the installer; downloaded on first use with the model, after the user agrees, into `%LOCALAPPDATA%\RuneRecorder\captions\runtime` | MIT | <https://github.com/CrispStrobe/CrispASR>, tag v0.8.55 (its release file `crispasr-windows-x86_64-vulkan.zip`, unmodified) |
| Whisper large-v3-turbo model, quantized (`ggml-large-v3-turbo-q5_0.bin`) | not shipped: downloaded on first use, after the user agrees, into `%LOCALAPPDATA%\RuneRecorder\captions\model` | MIT (OpenAI Whisper) | <https://huggingface.co/ggerganov/whisper.cpp>, revision `5359861c739e955e79d9a303bcbc70fb988958b1` (checked by its SHA-256) |
| Cohere Transcribe Arabic 07-2026 model, quantized (`cohere-transcribe-arabic-q8_0.gguf`) | not shipped: downloaded only when Arabic may be spoken (it is the chosen caption language, or Rune is in Arabic), after the user agrees, into `%LOCALAPPDATA%\RuneRecorder\captions\model` | Apache-2.0 (Cohere) | <https://huggingface.co/cstr/cohere-transcribe-arabic-07-2026-GGUF>, revision `dfd6d279cd26c4a8862e5af601976e5c552e709e` (checked by its SHA-256), a GGUF conversion of Cohere's model |

The Apache License 2.0 text ships as `licenses/Apache-2.0.txt`. CrispASR's license text ships as `licenses/CrispASR-MIT.txt` (Copyright (c) 2023-2026 The ggml authors; Copyright (c) 2020-present Silero Team). The notices of what CrispASR itself is built on are in its `THIRD_PARTY_NOTICES.txt`, downloaded with it.

The editor's text tool ships these fonts, unmodified, from Google Fonts (<https://github.com/google/fonts>, `ofl` folder, and <https://fonts.google.com> for the static Montserrat, Oswald and Russo One files), in `fonts`:

| Font | File | License | Copyright |
|---|---|---|---|
| Almarai | `Almarai-ExtraBold.ttf` | SIL Open Font License 1.1 | Copyright 2019 The Almarai Project Authors |
| Lalezar | `Lalezar-Regular.ttf` | SIL Open Font License 1.1 | Copyright 2015 The Lalezar Project Authors |
| Rakkas | `Rakkas-Regular.ttf` | SIL Open Font License 1.1 | Copyright 2016 Zeynep Akay |
| Aref Ruqaa | `ArefRuqaa-Bold.ttf` | SIL Open Font License 1.1 | Copyright 2015-2020 The Aref Ruqaa Project Authors |
| Cairo | `Cairo-Bold.ttf` | SIL Open Font License 1.1 | Copyright 2009 The Cairo Project Authors |
| Tajawal | `Tajawal-Bold.ttf` | SIL Open Font License 1.1 | Copyright 2018 Boutros International |
| Changa | `Changa-SemiBold.ttf` | SIL Open Font License 1.1 | Copyright 2018 The Changa Project Authors |
| Reem Kufi | `ReemKufi-Regular.ttf` | SIL Open Font License 1.1 | Copyright 2015-2022 The Reem Kufi Project Authors |
| Lemonada | `Lemonada-SemiBold.ttf` | SIL Open Font License 1.1 | Copyright 2011 The Lemonada Project Authors |
| Montserrat | `Montserrat-ExtraBold.ttf` | SIL Open Font License 1.1 | Copyright 2024 The Montserrat.Git Project Authors |
| Oswald | `Oswald-Bold.ttf` | SIL Open Font License 1.1 | Copyright 2016 The Oswald Project Authors |
| Russo One | `RussoOne-Regular.ttf` | SIL Open Font License 1.1 | Copyright (c) 2011-2012, Jovanny Lemonad (jovanny.ru), with Reserved Font Name "Russo" |
| Geist Mono | `GeistMono-*.ttf` | SIL Open Font License 1.1 | Copyright 2026 The Geist Project Authors |
| Inter | `Inter-*.ttf` | SIL Open Font License 1.1 | Copyright 2016 The Inter Project Authors |
| Alexandria | `Alexandria-*.ttf` (made from the variable font, one file a weight) | SIL Open Font License 1.1 | Copyright 2022 The Alexandria Project Authors (https://github.com/Gue3bara/Alexandria) |
| Cinzel | the letters of the name in the window and the setup (outlines) | SIL Open Font License 1.1 | Copyright 2020 The Cinzel Project Authors (https://github.com/NDISCOVER/Cinzel) |
| IBM Plex Sans Arabic | `IBMPlexSansArabic-*.ttf` | SIL Open Font License 1.1 | Copyright 2017 IBM Corp. with Reserved Font Name "Plex" |

Their license texts ship as `licenses/Almarai-OFL.txt`, `licenses/Lalezar-OFL.txt`, `licenses/Rakkas-OFL.txt`, `licenses/ArefRuqaa-OFL.txt`,
`licenses/Cairo-OFL.txt`, `licenses/Tajawal-OFL.txt`, `licenses/Changa-OFL.txt`, `licenses/ReemKufi-OFL.txt`, `licenses/Lemonada-OFL.txt`,
`licenses/Montserrat-OFL.txt`, `licenses/Oswald-OFL.txt`, `licenses/RussoOne-OFL.txt`, `licenses/Geist-OFL.txt`, `licenses/Inter-OFL.txt` and
`licenses/Alexandria-OFL.txt`, `licenses/Cinzel-OFL.txt`, `licenses/IBMPlexSansArabic-OFL.txt`.

The app's icons are the SVG path data of Phosphor Icons 2.1.1 (<https://github.com/phosphor-icons/core>), unmodified, compiled into the program:

| Component | File | License | Copyright |
|---|---|---|---|
| Phosphor Icons | `assets/icons.txt` | MIT | Copyright (c) 2023 Phosphor Icons |

Its license text ships as `licenses/Phosphor-MIT.txt`.

The X, TikTok and Instagram marks in the share panel are trademarks of their owners and only identify where a clip is posted. The round logo images were supplied by the project owner (TikTok's note filled in white and Instagram's circle trimmed to the image edge, for the dark tiles).

The interface to NVIDIA's encoder (`crates/media/src/nvenc/api.rs`, compiled into `RuneRecorder.exe` and `RuneStudio.exe`) is the part Rune uses of
**nvEncodeAPI.h** from the NVIDIA Video Codec SDK 12.1, MIT License, Copyright (c) 2010-2023 NVIDIA Corporation, taken from the
bindings in **nvidia-video-codec-sdk** 0.4.0, MIT License, Copyright 2023 Viliam Vadocz,
<https://github.com/ViliamVadocz/nvidia-video-codec-sdk>, cut down and written without bindgen's helpers. The encoder itself
(`nvEncodeAPI64.dll`) is part of NVIDIA's driver and not shipped. The license texts ship as `licenses/NVENC-MIT.txt`.

## The name's letters

The name RUNE (drawn as outlines in `crates/uikit/src/widgets/show.rs`) has the letters of **Cinzel**, SIL Open Font License 1.1;
its license text ships as `licenses/Cinzel-OFL.txt`. The font itself is not shipped.

