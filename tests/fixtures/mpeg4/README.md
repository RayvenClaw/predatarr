# MPEG-4 part 2 (XviD / DivX) test streams

Streams for the decoder in `src/codec/mpeg4` (docs/specs/streaming.md §17), each with the SHA-256 of
every picture as ffmpeg decodes it (`NAME.framehash`, one line per picture: planar Y, U, V, cropped to
the picture size, no padding). The decoder's pictures must hash the same, byte for byte.

ffmpeg is used only to *make* and *check* the streams, in a throwaway container; it is never part of
the product. Regenerate everything with

    docker run --rm -v "$PWD":/out:Z alpine:3.22 sh /out/gen.sh

The oracle is `ffmpeg -flags +bitexact -idct xvid -fps_mode passthrough` (ffmpeg 6.1 of Alpine 3.22):
the inverse DCT of Xvid and the exact (mismatch-controlled) MPEG dequantisation.

| stream | what it exercises |
|---|---|
| `p_only.avi` | I and P pictures, half-pel vectors, H.263 quantisation, AC prediction (`-flags +aic`) |
| `bframes.avi` / `bframes.mkv` | B pictures: direct (with and without delta), forward, backward, interpolated, "copy" of a skipped P macroblock; the Matroska one reads the VOL header from CodecPrivate |
| `qpel_bf.avi` | quarter-pel motion in all 16 positions, qpel direct mode |
| `mv4_qpel.avi` | four vectors per macroblock (8x8), qpel, chroma from four vectors, direct mode from 8x8 |
| `mpegquant.avi` | MPEG quantisation with the default matrices, mismatch control, AC prediction |
| `matrices.avi` | MPEG quantisation with custom intra/inter matrices |
| `odd_size.avi` | 100x76: not a multiple of 16, 8x8 vectors near the edge |
| `resync.avi` | video packets (resync markers) every ~150 bytes: packet headers, predictors reset at a packet start |
| `intra_only.avi` | all-intra, small quantiser: escape codes of all three kinds, big levels |
| `dquant.avi` | macroblock quantiser changes in intra, P and B macroblocks, AC prediction across a quantiser change |
| `noisy_fmp4.avi` | noise, `FMP4` tag, qpel, B pictures: large residuals |
| `synth_intra.m4v` | intra pictures written by `src/codec/mpeg4/synth.rs` with random content and every `intra_dc_vlc_thr` (no encoder writes a non-zero one): the DC travels in the coefficient code |

`src/codec/mpeg4/tests.rs::the_streams_exercise_the_decoder_paths_that_matter` counts which decoder
paths the streams reach and fails when one of the paths listed in `cov.rs` is never hit, so "matches
ffmpeg" cannot silently stop covering something.

`synth_intra.m4v` is made by the decoder crate's own test writer (a seed is chosen so that no coefficient
saturates: the standard clamps dequantised values to 12 bits, ffmpeg does not, and ffmpeg's SIMD inverse
DCT differed from the C algorithm in a few pixels on a stream with such sums):

    MPEG4_SYNTH_OUT=<dir> cargo test --lib synth -- --ignored     # inside the dev container

then `gen.sh` hashes it like the others. `bframes.mkv` is not bit-reproducible (the Matroska muxer writes
a random segment UID); its `.framehash` is, because it hashes pictures.

## tables_data.rs

`src/codec/mpeg4/tables_data.rs` holds the VLC code tables, default quantisation matrices, DC scale tables
and scans of ISO/IEC 14496-2 and H.263 as numbers. It was extracted by `gen_tables.sh` from the tables of
FFmpeg 7.1's `libavcodec` (`mpeg4data.h`, `h263data.c`, `mathtables.c`, `mpegvideodata.c`); the numbers
are defined by the standard. The decoder code itself is written from the standard's description. The
tables are checked by unit tests (every code decodes to its own symbol and the codes form a prefix code)
and by the streams above.
