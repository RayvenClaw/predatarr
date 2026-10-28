import { describe, expect, it } from "vitest";
import { qualityText } from "./ActionCard";

describe("a file's quality", () => {
  it("names the resolution the file name claims when the *arr read another from the video", () => {
    // An SD episode released as "720p", which Sonarr imports as WEBDL-480p.
    expect(
      qualityText("WEBDL-480p", "Little.Harbour.2003.S02E01.GERMAN.DL.720p.WEB.H264-TGRP.mkv"),
    ).toBe("WEBDL-480p (from the video; the name says 720p)");
  });

  it("stays as the *arr gives it when the name agrees or says nothing", () => {
    expect(qualityText("WEBDL-720p", "Show.S01E01.720p.WEB.H264-GRP.mkv")).toBe("WEBDL-720p");
    expect(qualityText("SDTV", "Show.S01E01.720p.HDTV.x264-GRP.mkv")).toBe("SDTV");
    expect(qualityText("Bluray-1080p", "Show.S01E01.BluRay.x264-GRP.mkv")).toBe("Bluray-1080p");
    expect(qualityText("", "Show.S01E01.720p.mkv")).toBe("");
    // A resolution has to stand on its own, not be part of a word or number.
    expect(qualityText("WEBDL-480p", "Show.S01E01.x1080px.mkv")).toBe("WEBDL-480p");
  });
});
