set -eu
R=/ref/ffmpeg-7.1/libavcodec
OUT=/out/tables_data.rs
# ext <file> <c-name>: the elements of a C array initializer, inner braces turned into tuples.
ext() {
  awk -v n="$2" '
    !on && index($0, n "[") && index($0, "=") { on=1; sub(/^[^=]*=/, ""); }
    on { print }
    on && /\};[ ]*$/ { on=0 }
  ' "$1" \
  | sed -e 's://.*$::' -e 's:/\*[^*]*\*/::g' \
  | tr -d '\n' \
  | sed -e 's/^[ ]*{//' -e 's/}[ ]*;[ ]*$//' -e 's/{/(/g' -e 's/}/)/g' -e 's/[ ]\+/ /g' -e 's/,[ ]*$//' -e 's/^[ ]*//'
}
emit_pairs()   { printf 'pub const %s: [(%s, %s); %s] = [%s];\n\n' "$1" "$4" "$5" "$2" "$(ext "$3" "$6")"; }
emit_singles() { printf 'pub const %s: [%s; %s] = [%s];\n\n' "$1" "$3" "$2" "$(ext "$4" "$5")"; }
{
echo '//! Tables of ISO/IEC 14496-2 (MPEG-4 part 2) and ITU-T H.263, as numbers from the standard.'
echo '//! Extracted by tests/fixtures/mpeg4/gen_tables.sh from FFmpeg 7.1 (libavcodec); not edited by hand.'
echo '//! Copyright (c) 2000, 2001 Fabrice Bellard, (c) 2002-2004 Michael Niedermayer. LGPL-2.1-or-later, used here'
echo '//! under GPL-3.0 (THIRD-PARTY.md).'
echo
emit_pairs DC_LUM 13 $R/mpeg4data.h u16 u8 ff_mpeg4_DCtab_lum
emit_pairs DC_CHROM 13 $R/mpeg4data.h u16 u8 ff_mpeg4_DCtab_chrom
emit_pairs INTRA_VLC 103 $R/mpeg4data.h u16 u8 ff_mpeg4_intra_vlc
emit_singles INTRA_LEVEL 102 u8 $R/mpeg4data.h ff_mpeg4_intra_level
emit_singles INTRA_RUN 102 u8 $R/mpeg4data.h ff_mpeg4_intra_run
emit_pairs INTER_VLC 103 $R/h263data.c u16 u8 ff_inter_vlc
emit_singles INTER_LEVEL 102 u8 $R/h263data.c ff_inter_level
emit_singles INTER_RUN 102 u8 $R/h263data.c ff_inter_run
emit_singles INTRA_MCBPC_CODE 9 u8 $R/h263data.c ff_h263_intra_MCBPC_code
emit_singles INTRA_MCBPC_BITS 9 u8 $R/h263data.c ff_h263_intra_MCBPC_bits
emit_singles INTER_MCBPC_CODE 28 u8 $R/h263data.c ff_h263_inter_MCBPC_code
emit_singles INTER_MCBPC_BITS 28 u8 $R/h263data.c ff_h263_inter_MCBPC_bits
emit_pairs CBPY 16 $R/h263data.c u8 u8 ff_h263_cbpy_tab
emit_pairs MVTAB 33 $R/h263data.c u8 u8 ff_mvtab
emit_singles DEFAULT_INTRA_MATRIX 64 u8 $R/mpeg4data.h ff_mpeg4_default_intra_matrix
emit_singles DEFAULT_INTER_MATRIX 64 u8 $R/mpeg4data.h ff_mpeg4_default_non_intra_matrix
emit_singles Y_DC_SCALE 32 u8 $R/mpeg4data.h ff_mpeg4_y_dc_scale_table
emit_singles C_DC_SCALE 32 u8 $R/mpeg4data.h ff_mpeg4_c_dc_scale_table
emit_singles DC_THRESHOLD 8 u8 $R/mpeg4data.h ff_mpeg4_dc_threshold
emit_singles ZIGZAG 64 u8 $R/mathtables.c ff_zigzag_direct
emit_singles ALT_HORIZONTAL 64 u8 $R/mpegvideodata.c ff_alternate_horizontal_scan
emit_singles ALT_VERTICAL 64 u8 $R/mpegvideodata.c ff_alternate_vertical_scan
} > $OUT
