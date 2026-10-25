"""Release titles for the release-filter corpus (docs/specs/release-filter.md §11).

Movie-style titles go to Radarr, episode-style titles to Sonarr. Each name part is combined with each
tag part, so every quality pattern is seen behind several names and name shapes.
"""

MOVIES = [
    "The.Matrix.1999",
    "Dune Part Two 2024",
    "Blade_Runner_2049_2017",
    "Spirited.Away.2001",
    "Die.Hard.1988",
]

SHOWS = [
    "Breaking.Bad.S01E01",
    "The Office US S02E03",
    "Shogun.2024.S01E05",
    "Severance.S02E10",
]

TAGS = [
    "1080p.BluRay.x264-SPARKS",
    "720p.BluRay.x264-AMIABLE",
    "2160p.UHD.BluRay.x265.10bit.HDR.DTS-HD.MA.5.1-SWTYBLZ",
    "2160p.BluRay.REMUX.HEVC.DV.TrueHD.Atmos.7.1-FGT",
    "1080p.BluRay.REMUX.AVC.DTS-HD.MA.5.1-FraMeSToR",
    "BluRay.1080p.REMUX.AVC.DTS-HD.MA-EPSiLON",
    "1080p.Remux.AVC.FLAC.2.0-NOGRP",
    "UHD.BluRay.2160p.REMUX.HEVC.HDR-NOGRP",
    "1080p.BDRip.x265-NOGRP",
    "720p.BRRip.x264-YIFY",
    "480p.BluRay.x264-NOGRP",
    "576p.BluRay.x264-NOGRP",
    "BDRip.XviD-NOGRP",
    "COMPLETE.UHD.BLURAY-COASTER",
    "1080p.BluRay.AVC.DTS-HD.MA.5.1-BDMV",
    "1080p.WEB-DL.DD5.1.H.264-NTb",
    "1080p.AMZN.WEB-DL.DDP5.1.H.264-FLUX",
    "2160p.NF.WEB-DL.DDP5.1.Atmos.DV.HDR.H.265-FLUX",
    "720p.WEB-DL.AAC2.0.H.264-NOGRP",
    "480p.WEB-DL.x264-NOGRP",
    "1080p.WEBDL.x264-NOGRP",
    "1080p.WEB.h264-ETHEL",
    "2160p.WEB.H265-NOGRP",
    "720p.WEB.x264-NOGRP",
    "1080p.WEBRip.x264-RARBG",
    "1080p.WEBRip.x265.10bit-NOGRP",
    "720p.WEB-Rip.x264-NOGRP",
    "2160p.WEBRip.x265-NOGRP",
    "480p.WEBRip.x264-NOGRP",
    "1080p.HMAX.WEBRip.DDP5.1.x264-NOGRP",
    "720p.HDTV.x264-KILLERS",
    "1080p.HDTV.x264-NOGRP",
    "2160p.HDTV.x265-NOGRP",
    "1080i.HDTV.MPEG2-NOGRP",
    "HDTV.x264-LOL",
    "PDTV.XviD-NOGRP",
    "DVDRip.XviD-NOGRP",
    "DVD9-NOGRP",
    "PAL.DVDR-NOGRP",
    "DVDSCR.XviD-NOGRP",
    "HDCAM.x264-NOGRP",
    "CAM.x264-NOGRP",
    "CAMRip.XviD-NOGRP",
    "HDTS.x264-NOGRP",
    "TS.XViD-NOGRP",
    "TELESYNC.x264-NOGRP",
    "TELECINE.x264-NOGRP",
    "WORKPRINT.XviD-NOGRP",
    "R5.LiNE.XviD-NOGRP",
    "HC.HDRip.x264-NOGRP",
    "PROPER.1080p.BluRay.x264-NOGRP",
    "REPACK.720p.WEB-DL.x264-NOGRP",
    "1080p.WEB-DL.x264.v2-NOGRP",
    "REAL.PROPER.1080p.WEB.h264-NOGRP",
    "German.DL.1080p.BluRay.x264-NOGRP",
    "MULTi.1080p.WEB.x264-NOGRP",
    "3D.1080p.BluRay.Half-SBS.x264-NOGRP",
    "1080p.x264-NOGRP",
    "WEB-DL.x264-NOGRP",
    "4K.UHD.BluRay.x265-NOGRP",
    "2160p.UHD.BluRay.x265-NOGRP",
    "1080p.Blu-Ray.x264-NOGRP",
    "[1080p] [WEB-DL] [x264]",
    "1080p.BluRay.x264.DTS-WiKi",
    "1080p.BluRay.x264",
    "720p.BluRay.x264-",
    "1080p.BluRay.x264-NOGRP[rartv]",
    "Bluray.1080p.x264-NOGRP",
    "1080p.UHD.BluRay.x265-NOGRP",
    "2160p.WEB-DL.DV.HDR10.HEVC-NOGRP",
    "1080p.DSNP.WEB-DL.DDP5.1.H.264-NOGRP",
    "720p.iTunes.WEB-DL.x264-NOGRP",
    "1080p.BluRay.10bit.x265-Tigole",
    "1080p.WEB-DL.H264.AC3-EVO",
    "SDTV.x264-NOGRP",
    "BR-DISK-NOGRP",
    "Raw-HD-NOGRP",
]

ANIME = [
    "[SubsPlease] Frieren - 12 (1080p) [A1B2C3D4]",
    "[Erai-raws] Frieren - 12 [720p][Multiple Subtitle]",
    "[Judas] Frieren - S01E12 [1080p][HEVC x265 10bit][Eng-Subs]",
    "Frieren.S01E12.1080p.WEB.H264-SENPAI",
    "[EMBER] Frieren (2023) (Season 1) [BDRip] [1080p Dual Audio HEVC 10 bits]",
]


def movie_titles():
    return [f"{m}.{t}" if "." in m else f"{m} {t}" for m in MOVIES for t in TAGS]


def show_titles():
    return [f"{s}.{t}" if "." in s else f"{s} {t}" for s in SHOWS for t in TAGS] + ANIME
