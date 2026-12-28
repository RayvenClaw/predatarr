# Third-party code in this repository

predatarr is `GPL-3.0-only`. These parts come from other projects and keep their own notices. Dependencies are not
listed here: `Cargo.lock` and `web/pnpm-lock.yaml` pin them, `cargo deny check` holds the crates to an allow-list, and
the image build collects their license texts (`docker/licenses.sh`, `web/scripts/licenses.mjs`). Those of the Android
app are in `android/gradle/libs.versions.toml`, and their license texts in `android/licences/`, which the app shows. The
app also has the shaders listed below, with their notices.

| Where | From | License |
|---|---|---|
| `src/filter/{language,quality,title,facts}.rs` | Ported from `LanguageParser`, `Language`, `QualityParser`, `MediaFileExtensions`, `Parser`, `ReleaseGroupParser` and `TorznabRssParser` of [Sonarr](https://github.com/Sonarr/Sonarr) and [Radarr](https://github.com/Radarr/Radarr), Copyright 2010-2025 their contributors | GPL-3.0 |
| `src/codec/mpeg4/tables_data.rs` | Extracted from [FFmpeg](https://ffmpeg.org) 7.1 (`mpeg4data.h`, `h263data.c`, `mathtables.c`, `mpegvideodata.c`), Copyright 2000, 2001 Fabrice Bellard, 2002-2004 Michael Niedermayer | LGPL-2.1-or-later, used under GPL-3.0 |
| `src/codec/dts/large_tables.rs` | Extracted from [FFmpeg](https://ffmpeg.org) 7.1.1 (`dcadata.c`), Copyright 2004 Gildas Bazin, 2006 Benjamin Larsson | LGPL-2.1-or-later, used under GPL-3.0 |
| `src/codec/mpeg4/idct.rs` | Follows Xvid's inverse DCT as in FFmpeg's `xvididct.c`, Copyright 2006-2011 Xvid Solutions GmbH | LGPL-2.1-or-later, used under GPL-3.0 |
| `src/codec/mp3/tables.rs` | Copied from the `puremp3` crate 0.1.0 | MIT OR CC0-1.0, used under CC0-1.0 |
| `src/vfs/rarppm.rs` | Follows Dmitry Shkarin's PPMd var.H; libarchive's `archive_ppmd7.c` (Igor Pavlov) is the same model and range coder | Public domain |
| `web/src/pages/watch/shaders/glsl/anime4k/` | [Anime4K](https://github.com/bloc97/Anime4K), Copyright 2019-2021 bloc97 | MIT; the two `AutoDownscalePre` files are Unlicense |
| `web/src/pages/watch/shaders/glsl/{fsr,cas}.glsl` | Written from AMD FidelityFX FSR 1.0 and CAS, Copyright 2020, 2021 Advanced Micro Devices, Inc. | MIT |
| `android/app/src/main/java/at/linuxio/predatarr/ui/Icons.kt` | Icons of [Lucide](https://lucide.dev), Copyright Lucide Icons and Contributors, some from Feather, Copyright 2013-present Cole Bemis | ISC and MIT |
| `android/gradle/wrapper/`, `android/gradlew*` | The wrapper of [Gradle](https://gradle.org); not in the app | Apache-2.0 |
| `tests/fixtures/rar/` | Archives of the [libarchive](https://github.com/libarchive/libarchive) test suite; not in the image | BSD-2-Clause |

The decoders and encoders for AC-3, E-AC-3, DTS and H.264 are written from the published standards, but for the two DTS
tables above, which the standard leaves out. A copyright license
does not grant patents that others may hold on such formats.

Why version 3 only: Sonarr and Radarr name version 3 without "or any later version", so the ported parser cannot be
offered under a later one. Apache-2.0 dependencies (`aws-lc-rs`, `ring`, hls.js, Video.js) rule out version 2.
