import { describe, expect, it } from "vitest";
import { baseName, kindOf, packingNote, sizeText, tree, type Entry } from "./files";

const entry = (name: string, over: Partial<Entry> = {}): Entry => ({
  id: 0,
  name,
  size: 1024,
  size_exact: true,
  resume_key: "",
  watched: false,
  resume_seconds: 0,
  kind: "other",
  parts: 1,
  packing: "file",
  encrypted: false,
  ...over,
});

describe("the tree of a release", () => {
  it("groups paths into folders, folders first, each by name", () => {
    const root = tree([
      entry("b.txt", { id: 1 }),
      entry("Docs/Part 2/z.pdf", { id: 2 }),
      entry("books/a.epub", { id: 3 }),
      entry("A.txt", { id: 4 }),
      entry("Docs/Part 2/y.pdf", { id: 5 }),
    ]);
    expect(root.files.map((f) => f.name)).toEqual(["A.txt", "b.txt"]);
    expect(root.folders.map((f) => f.name)).toEqual(["books", "Docs"]);
    const docs = root.folders.find((f) => f.name === "Docs");
    expect(docs?.folders.map((f) => f.path)).toEqual(["Docs/Part 2"]);
    expect(docs?.folders[0]?.files.map((f) => baseName(f.name))).toEqual(["y.pdf", "z.pdf"]);
    expect([root.count, docs?.count]).toEqual([5, 2]);
  });

  it("copes with odd paths: doubled and trailing slashes, a dot-dot folder, nothing at all", () => {
    expect(tree([]).count).toBe(0);
    const root = tree([entry("a//b.txt"), entry("../up.txt"), entry("x/")]);
    expect(root.folders.map((f) => f.path).sort()).toEqual(["..", "a", "x"]);
    expect(root.count).toBe(3);
  });
});

describe("what a row says", () => {
  it("knows three kinds and calls everything else other", () => {
    expect(
      ["video", "image", "epub", "other", "zip", ""].map((k) => kindOf(entry("x", { kind: k }))),
    ).toEqual(["video", "image", "epub", "other", "other", "other"]);
  });

  it("marks a size nobody measured as about right", () => {
    expect(sizeText(entry("a"))).toBe("1.0 KB");
    expect(sizeText(entry("a", { size_exact: false }))).toBe("about 1.0 KB");
  });

  it("says how a file is stored only when that is more than a file", () => {
    expect(packingNote(entry("a"))).toBeNull();
    expect(packingNote(entry("a", { packing: "rar", parts: 12 }))).toBe("in a RAR archive");
    expect(packingNote(entry("a", { packing: "7z", encrypted: true }))).toBe(
      "in a 7z archive, encrypted",
    );
    expect(packingNote(entry("a", { packing: "split", parts: 3 }))).toBe("split into 3 pieces");
    expect(packingNote(entry("a", { packing: "zip", parts: 1 }))).toBe("in a ZIP archive");
  });
});
