# Third-party code in this repository

predatarr is `GPL-3.0-only`. These parts come from other projects and keep their own notices. Dependencies are
pinned by lockfile, and `cargo deny check` holds the crates to an allow-list.

| Where | From | License |
|---|---|---|
| `src/filter/language.rs` | Ported from `LanguageParser` and `Language` of [Sonarr](https://github.com/Sonarr/Sonarr) and [Radarr](https://github.com/Radarr/Radarr), Copyright 2010-2025 their contributors | GPL-3.0 |
| `src/vfs/rarppm.rs` | Follows Dmitry Shkarin's PPMd var.H; libarchive's `archive_ppmd7.c` (Igor Pavlov) is the same model and range coder | Public domain |
| `tests/fixtures/rar/` | Archives of the [libarchive](https://github.com/libarchive/libarchive) test suite; not in the image | BSD-2-Clause |

The decoders and encoders for AC-3, E-AC-3, DTS and H.264 are written from the published standards. A copyright license
does not grant patents that others may hold on such formats.

Why version 3 only: Sonarr and Radarr name version 3 without "or any later version", so the ported parser cannot be
offered under a later one. Apache-2.0 dependencies (`ring`, hls.js, Video.js) rule out version 2.
