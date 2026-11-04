import { describe, expect, it } from "vitest";
import { command, isPlainLink, playlistText, vlcLink } from "./players";

const LINK = "https://predatarr.lan:9797/cast/s1/1793000000/ab12/master.m3u8?audio=1";

describe("external player helpers", () => {
  it("make a playlist, a vlc link and commands from the cast link", () => {
    expect(playlistText(LINK)).toBe(`#EXTM3U\n#EXTINF:-1,predatarr stream\n${LINK}\n`);
    expect(vlcLink(LINK)).toBe(`vlc://${LINK}`);
    expect(command("mpv", LINK)).toBe(`mpv '${LINK}'`);
    expect(command("vlc", LINK)).toBe(`vlc '${LINK}'`);
  });

  it("never put anything odd into a file or a shell line", () => {
    for (const bad of [
      "ftp://x/a",
      "https://x/a b",
      "https://x/a'; rm -rf ~ #",
      "https://x/a\nhttps://evil/",
      "https://x/`id`",
      "https://x/$(id)",
      "javascript:alert(1)",
    ]) {
      expect(isPlainLink(bad), bad).toBe(false);
      expect(playlistText(bad)).toBeNull();
      expect(vlcLink(bad)).toBeNull();
      expect(command("mpv", bad)).toBeNull();
    }
  });
});
