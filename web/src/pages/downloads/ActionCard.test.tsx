import { describe, expect, it } from "vitest";
import type { Instance, QueueAction } from "../../api/queries";
import { instance } from "../../test/fixtures";
import { approvalText, qualityText } from "./ActionCard";

describe("what approving a removal says", () => {
  const action = (reason: string) => ({ action: "remove", reason }) as QueueAction;
  const inst = (settings: Partial<Instance["settings"]>): Instance => {
    const base = instance();
    return { ...base, settings: { ...base.settings, ...settings } };
  };

  it("leaves the download client out when the setting does, also for a running download", () => {
    const off = inst({ queue_remove_from_client: false });
    expect(approvalText(action("pending_not_upgrade"), off)).not.toMatch(/download client/);
    expect(approvalText(action("stalled"), off)).not.toMatch(/download client/);
    const on = inst({ queue_remove_from_client: true });
    expect(approvalText(action("pending_not_upgrade"), on)).toMatch(/download client/);
  });

  it("names the blocklist whenever the server forces it", () => {
    const off = { queue_blocklist: false, queue_not_upgrade_trust_arr: false };
    expect(approvalText(action("stalled"), inst(off))).not.toMatch(/blocklisted/);
    expect(approvalText(action("not_upgrade"), inst(off))).not.toMatch(/blocklisted/);
    expect(approvalText(action("pending_not_upgrade"), inst(off))).toMatch(/blocklisted/);
    const trusting = { ...off, queue_not_upgrade_trust_arr: true };
    expect(approvalText(action("not_upgrade"), inst(trusting))).toMatch(/blocklisted/);
    expect(approvalText(action("stalled"), inst(trusting))).not.toMatch(/blocklisted/);
  });
});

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
