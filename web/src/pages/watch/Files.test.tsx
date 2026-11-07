import { screen, waitFor, within } from "@testing-library/react";
import { useState } from "react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { apiError, mockApi } from "../../test/mockApi";
import { renderPage } from "../../test/render";
import { FileBrowser } from "./Files";
import type { Entry } from "./files";
import { progress } from "./steps.fixture";
import type { StreamInfo } from "./stream";

const entry = (id: number, name: string, kind: string, over: Partial<Entry> = {}): Entry => ({
  id,
  name,
  size: 2_000_000,
  size_exact: true,
  resume_key: "",
  watched: false,
  resume_seconds: 0,
  kind,
  parts: 1,
  packing: "file",
  encrypted: false,
  ...over,
});

const FILES: Entry[] = [
  entry(0, "Shelf/Cover.png", "image"),
  entry(1, "Shelf/Tale.epub", "epub"),
  entry(2, "Shelf/Second.png", "image", { size_exact: false }),
  entry(3, "notes.txt", "other"),
  entry(4, "Film.mkv", "video", { packing: "rar", parts: 9 }),
  entry(5, "repair.par2", "other"),
];

const info = (over: Partial<StreamInfo> = {}): StreamInfo => ({
  id: "s1",
  phase: "browse",
  ready: null,
  failure: null,
  saveable: false,
  library_id: null,
  library_poster: false,
  file_name: null,
  download_stopped: false,
  browsable: true,
  notice: null,
  unlockable: false,
  progress: progress(),
  ...over,
});

const BOOK = {
  title: "The Tale",
  authors: ["A. Writer", "B. Other"],
  language: "en",
  chapters: [
    { index: 0, title: "First" },
    { index: 1, title: "Second" },
  ],
};

const chapter = (title: string, text: string) => ({
  title,
  cut: false,
  blocks: [
    { kind: "h1", runs: [run(title)], depth: 0, marker: "", resource: null, alt: "" },
    {
      kind: "p",
      runs: [run(text), run("bold", { bold: true })],
      depth: 0,
      marker: "",
      resource: null,
      alt: "",
    },
    { kind: "li", runs: [run("item")], depth: 1, marker: "2.", resource: null, alt: "" },
    { kind: "image", runs: [], depth: 0, marker: "", resource: 7, alt: "A drawing" },
  ],
});

const run = (text: string, over: Record<string, boolean> = {}) => ({
  text,
  bold: false,
  italic: false,
  code: false,
  sup: false,
  sub: false,
  ...over,
});

function setup(over: Partial<StreamInfo> = {}, files: Entry[] = FILES) {
  const api = mockApi({
    "GET /stream/{id}/files": { status: 200, body: { entries: files, truncated: false } },
    "POST /stream/{id}/files/{n}/play": () => ({ status: 200, body: info({ phase: "checking" }) }),
    "PUT /positions/{key}": { status: 204 },
    "GET /stream/{id}/files/{n}/epub": { status: 200, body: BOOK },
    "GET /stream/{id}/files/{n}/epub/chapters/{c}": (_, p) => ({
      status: 200,
      body: p.c === "0" ? chapter("First", "Once upon a time") : chapter("Second", "The end"),
    }),
  });
  renderPage(<FileBrowser info={info(over)} />, { path: "/watch/s1", route: "/watch/:id" });
  return api;
}

describe("the list of files", () => {
  it("shows folders and rows, a button only where the file opens", async () => {
    setup();
    const list = await screen.findByText("Files in this release");
    expect(list).toBeTruthy();
    const shelf = screen.getByText("Shelf").closest("details") as HTMLElement;
    expect(within(shelf).getByRole("button", { name: "View Cover.png" })).toBeTruthy();
    expect(within(shelf).getByRole("button", { name: "Read Tale.epub" })).toBeTruthy();
    expect(within(shelf).getByText("about 1.9 MB")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Play Film.mkv" })).toBeTruthy();
    expect(screen.getByText("in a RAR archive")).toBeTruthy();
    // The text and the repair file open nowhere here, and download like any file.
    for (const name of ["notes.txt", "repair.par2"]) {
      const row = screen.getByText(name).closest("li") as HTMLElement;
      expect(within(row).queryByRole("button")).toBeNull();
      const link = within(row).getByRole("link", { name: `Download ${name}` });
      expect(link.getAttribute("href")).toMatch(/\/api\/v1\/stream\/.+\/files\/\d+\/download$/);
      expect(link.hasAttribute("download")).toBe(true);
    }
    expect(screen.getByRole("link", { name: "Download Film.mkv" })).toBeTruthy();
    expect(screen.getByText(/Pick a video to play/)).toBeTruthy();
  });

  it("says so when there is no video, and shows why the last pick did not play", async () => {
    setup(
      { notice: { code: "unsupported", message: "This release cannot be streamed: no." } },
      FILES.filter((f) => f.kind !== "video"),
    );
    expect(await screen.findByText(/has no video this player can open/)).toBeTruthy();
    expect(screen.getByRole("alert").textContent).toContain("cannot be streamed");
  });

  it("starts the video the user picks", async () => {
    const api = setup();
    await userEvent.click(await screen.findByRole("button", { name: "Play Film.mkv" }));
    await waitFor(() => expect(api.find("POST", "/stream/s1/files/4/play")).toHaveLength(1));
  });

  it("says when the server lists no more than a part, and when it lists nothing", async () => {
    mockApi({ "GET /stream/{id}/files": { status: 200, body: { entries: [], truncated: true } } });
    renderPage(<FileBrowser info={info()} />, { path: "/watch/s1", route: "/watch/:id" });
    expect(await screen.findByText("Nothing to list")).toBeTruthy();
    expect(screen.getByText(/more files than are listed/)).toBeTruthy();
  });

  it("reports a list that cannot be had", async () => {
    mockApi({ "GET /stream/{id}/files": { status: 409, body: apiError("not_ready") } });
    renderPage(<FileBrowser info={info()} />, { path: "/watch/s1", route: "/watch/:id" });
    expect(await screen.findByText("Could not list the files")).toBeTruthy();
  });
});

describe("a picture", () => {
  it("opens in a dialog served by the stream and steps through the release's pictures", async () => {
    setup();
    await userEvent.click(await screen.findByRole("button", { name: "View Cover.png" }));
    const dialog = await screen.findByRole("dialog");
    const image = within(dialog).getByRole("img", { name: "Cover.png" });
    expect(image.getAttribute("src")).toMatch(/\/api\/v1\/stream\/s1\/files\/0\/image$/);
    expect(within(dialog).getByText("Picture 1 of 2")).toBeTruthy();
    expect(
      (within(dialog).getByRole("button", { name: "Previous" }) as HTMLButtonElement).disabled,
    ).toBe(true);
    await userEvent.click(within(dialog).getByRole("button", { name: "Next" }));
    expect(within(dialog).getByRole("img", { name: "Second.png" }).getAttribute("src")).toMatch(
      /files\/2\/image$/,
    );
    await userEvent.keyboard("{ArrowLeft}");
    expect(within(dialog).getByRole("img", { name: "Cover.png" })).toBeTruthy();
    await userEvent.click(within(dialog).getByRole("button", { name: "Close" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("says so when the picture will not load", async () => {
    setup();
    await userEvent.click(await screen.findByRole("button", { name: "View Cover.png" }));
    const dialog = await screen.findByRole("dialog");
    const image = within(dialog).getByRole("img", { name: "Cover.png" });
    image.dispatchEvent(new Event("error"));
    expect(await within(dialog).findByText(/could not be opened/)).toBeTruthy();
  });
});

describe("a book", () => {
  it("is read chapter by chapter in plain text, and closes back to the list", async () => {
    const api = setup();
    await userEvent.click(await screen.findByRole("button", { name: "Read Tale.epub" }));
    expect(await screen.findByRole("heading", { name: "The Tale" })).toBeTruthy();
    expect(screen.getByText("A. Writer, B. Other")).toBeTruthy();
    const page = await screen.findByRole("article", { name: "First" });
    // The book's first heading sits below the page's own title.
    expect(within(page).getByRole("heading", { level: 2, name: "First" })).toBeTruthy();
    expect(within(page).getByText("bold").tagName).toBe("STRONG");
    expect(within(page).getByText("2.")).toBeTruthy();
    expect(within(page).getByRole("img", { name: "A drawing" }).getAttribute("src")).toMatch(
      /files\/1\/epub\/resources\/7$/,
    );
    expect((screen.getByRole("button", { name: "Previous" }) as HTMLButtonElement).disabled).toBe(
      true,
    );

    await userEvent.click(screen.getByRole("button", { name: "Next" }));
    expect(await screen.findByRole("article", { name: "Second" })).toBeTruthy();
    expect((screen.getByRole("button", { name: "Next" }) as HTMLButtonElement).disabled).toBe(true);
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Chapter" }), "0");
    expect(await screen.findByRole("article", { name: "First" })).toBeTruthy();
    expect(api.find("GET", "/stream/s1/files/1/epub/chapters/0")).toHaveLength(1);

    await userEvent.click(screen.getByRole("button", { name: "Back to the files" }));
    expect(await screen.findByText("Files in this release")).toBeTruthy();
  });

  it("shows why a book cannot be opened", async () => {
    mockApi({
      "GET /stream/{id}/files": { status: 200, body: { entries: FILES, truncated: false } },
      "GET /stream/{id}/files/{n}/epub": {
        status: 422,
        body: apiError(
          "damaged",
          "This file is damaged or built in a way this reader cannot open.",
        ),
      },
    });
    renderPage(<FileBrowser info={info()} />, { path: "/watch/s1", route: "/watch/:id" });
    await userEvent.click(await screen.findByRole("button", { name: "Read Tale.epub" }));
    expect(await screen.findByText("Could not open this book")).toBeTruthy();
    expect(screen.getByText(/damaged or built in a way/)).toBeTruthy();
    vi.restoreAllMocks();
  });
});

describe("watched marks", () => {
  it("shows a mark on a watched video and flips it, keeping the resume point", async () => {
    const user = userEvent.setup();
    const film = entry(4, "Film.mkv", "video", {
      resume_key: "k".repeat(64),
      watched: true,
      resume_seconds: 90,
    });
    const api = setup({}, [film, entry(5, "Other.mkv", "video", { resume_key: "j".repeat(64) })]);
    await screen.findByText("Files in this release");
    expect(screen.getByText("Watched", { selector: "span" })).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "Mark unwatched Film.mkv" }));
    await waitFor(() => expect(api.find("PUT", `/positions/${"k".repeat(64)}`)).toHaveLength(1));
    expect(api.find("PUT", `/positions/${"k".repeat(64)}`)[0]?.body).toEqual({ watched: false });
    await screen.findByRole("button", { name: "Mark watched Film.mkv" });
  });
});

describe("returning to the list", () => {
  it("reads the marks and resume points again after a video played", async () => {
    const user = userEvent.setup();
    const key = "k".repeat(64);
    let film = entry(4, "Film.mkv", "video", { resume_key: key });
    const api = mockApi({
      "GET /stream/{id}/files": () => ({
        status: 200,
        body: { entries: [film], truncated: false },
      }),
      "PUT /positions/{key}": { status: 204 },
    });
    // The watch page swaps the list for the player and back.
    function Toggle() {
      const [open, setOpen] = useState(true);
      return (
        <>
          <button type="button" onClick={() => setOpen((o) => !o)}>
            toggle
          </button>
          {open && <FileBrowser info={info()} />}
        </>
      );
    }
    renderPage(<Toggle />);
    await screen.findByRole("button", { name: "Mark watched Film.mkv" });
    await user.click(screen.getByRole("button", { name: "toggle" }));
    // Meanwhile the player saved 25 minutes and the server marked the video watched.
    film = { ...film, watched: true, resume_seconds: 1500 };
    await user.click(screen.getByRole("button", { name: "toggle" }));
    await user.click(await screen.findByRole("button", { name: "Mark unwatched Film.mkv" }));
    await waitFor(() => expect(api.find("PUT", `/positions/${key}`)).toHaveLength(1));
    expect(api.find("PUT", `/positions/${key}`)[0]?.body).toEqual({ watched: false });
  });
});
