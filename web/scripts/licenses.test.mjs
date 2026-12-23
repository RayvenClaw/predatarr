// @vitest-environment node
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { leadingComment, render } from "./licenses.mjs";

describe("licenses", () => {
  let dir = "";
  beforeEach(() => {
    dir = mkdtempSync(join(tmpdir(), "licenses-"));
    mkdirSync(join(dir, "pkg"));
  });
  afterEach(() => rmSync(dir, { recursive: true, force: true }));
  const listed = () => ({
    MIT: [{ name: "@scope/pkg", license: "MIT", paths: [join(dir, "pkg")] }],
  });

  it("holds predatarr's license, each package's and the shaders'", () => {
    writeFileSync(join(dir, "pkg", "LICENSE.md"), "Copyright (c) Someone");
    const text = render(listed(), "GPL TEXT", dir);
    expect(text).toContain("GPL TEXT");
    expect(text).toContain("@scope/pkg (MIT)");
    expect(text).toContain("Copyright (c) Someone");
    expect(text).toContain("bloc97");
    expect(text).toContain("Advanced Micro Devices");
    expect(text).toContain("free and unencumbered software");
  });

  it("fails for a package without a license text, unless one is kept for it", () => {
    expect(() => render(listed(), "GPL TEXT", dir)).toThrow("@scope/pkg has no license file");
    writeFileSync(join(dir, "@scope__pkg.txt"), "Kept text");
    expect(render(listed(), "GPL TEXT", dir)).toContain("Kept text");
  });

  it("takes only the comment a shader starts with", () => {
    expect(leadingComment("// a\n//\n// b\n//!DESC x\n// c")).toBe("a\n\nb");
  });
});
