import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { useNavigate } from "react-router";
import { describe, expect, it } from "vitest";
import { item } from "../../test/fixtures";
import { apiError, mockApi, type Call } from "../../test/mockApi";
import { currentLocation, renderPage } from "../../test/render";
import { buildEntries } from "./FindingsTable";
import { FindingsPage } from "./FindingsPage";

const ITEMS = [item(1), item(2), item(3), item(4)];
const FACETS = {
  total: 4,
  status: { violation: 4 },
  kind: { audio: 4 },
  instance: { "1": 4 },
  blocked: 0,
};

function server(extra = {}) {
  return mockApi({
    "GET /items": { status: 200, body: { items: ITEMS, next_cursor: null } },
    "GET /items/facets": { status: 200, body: FACETS },
    "GET /instances": { status: 200, body: [] },
    "GET /languages": { status: 200, body: [] },
    ...extra,
  });
}

const renderFindings = (path = "/findings", before: string[] = []) =>
  renderPage(
    <>
      <BackButton />
      <FindingsPage />
    </>,
    { path, route: "/findings", before },
  );

/** The browser's Back button. */
function BackButton() {
  const navigate = useNavigate();
  return <button onClick={() => void navigate(-1)}>Browser back</button>;
}

const DETAIL = {
  item: item(1),
  original_language: { code: "eng", name: "English", raw: "English" },
  target: { id: 1, name: "German household" },
  fix: null,
  warnings: [],
  tags: [],
  hunt: { state: "idle", attempts: 0 },
  release_check: { running: false, error: null, last: null },
  file: null,
  trace: { accept: "fail", alternatives: [] },
};

async function grid() {
  return screen.findByRole("grid", { name: "Findings" });
}

function rowFor(title: string) {
  const row = screen.getByRole("link", { name: title }).closest('[role="row"]');
  if (!(row instanceof HTMLElement)) throw new Error(`no row for ${title}`);
  return row;
}

describe("findings table actions", () => {
  it("ignores the selected rows with one POST to /items/actions", async () => {
    const api = server({
      "POST /items/actions": { status: 200, body: { affected: 2 } },
    });
    renderFindings();
    await grid();
    fireEvent.click(screen.getByLabelText("Select Movie 1 (2020)"));
    fireEvent.click(screen.getByLabelText("Select Movie 3 (2020)"));
    expect(screen.getByText("2 selected")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Ignore…" }));
    const dialog = await screen.findByRole("dialog", { name: "Ignore 2 items" });
    fireEvent.change(within(dialog).getByLabelText("Reason (optional)"), {
      target: { value: "  fan dub only " },
    });
    fireEvent.click(within(dialog).getByRole("button", { name: "Ignore" }));

    await waitFor(() => expect(api.find("POST", "/items/actions")).toHaveLength(1));
    const [call] = api.find("POST", "/items/actions");
    expect(call?.headers.get("content-type")).toBe("application/json");
    expect(call?.body).toEqual({ action: "ignore", item_ids: [1, 3], reason: "fan dub only" });
    expect(await screen.findByText("Ignored 2 items.")).toBeTruthy();
    await waitFor(() => expect(screen.queryByText("2 selected")).toBeNull());
  });

  it("selects a range with shift-click and unignores it", async () => {
    const api = server({
      "POST /items/actions": { status: 200, body: { affected: 3 } },
    });
    renderFindings();
    await grid();
    fireEvent.click(screen.getByLabelText("Select Movie 2 (2020)"));
    fireEvent.click(screen.getByLabelText("Select Movie 4 (2020)"), { shiftKey: true });
    expect(screen.getByText("3 selected")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Unignore" }));
    await waitFor(() => expect(api.find("POST", "/items/actions")).toHaveLength(1));
    expect(api.find("POST", "/items/actions")[0]?.body).toEqual({
      action: "unignore",
      item_ids: [2, 3, 4],
    });
  });

  it("does not stretch a shift-click range from an item the new filter left out", async () => {
    server({
      "GET /items": (call: Call) => ({
        status: 200,
        body: {
          items: call.url.searchParams.get("q") ? ITEMS.slice(2) : ITEMS,
          next_cursor: null,
        },
      }),
    });
    renderFindings();
    await grid();
    fireEvent.click(screen.getByLabelText("Select Movie 1 (2020)"));
    fireEvent.change(screen.getByLabelText("Search titles"), { target: { value: "movie" } });
    await waitFor(() => expect(screen.queryByLabelText("Select Movie 1 (2020)")).toBeNull());
    fireEvent.click(screen.getByLabelText("Select Movie 4 (2020)"), { shiftKey: true });
    expect(screen.getByText("1 selected")).toBeTruthy();
  });

  it("says visibly what a bulk action did, skipped items included, and blocks a second one", async () => {
    server({ "POST /items/actions": { status: 200, body: { affected: 1 } } });
    renderFindings();
    await grid();
    fireEvent.click(screen.getByLabelText("Select Movie 1 (2020)"));
    fireEvent.click(screen.getByLabelText("Select Movie 2 (2020)"));
    const bar = screen.getByRole("region", { name: "Bulk actions" });
    fireEvent.click(within(bar).getByRole("button", { name: "Hunt" }));
    // While it runs, no other action can start.
    expect(within(bar).getByRole("button", { name: "Reset" })).toHaveProperty("disabled", true);
    const note = await screen.findByText(
      "Queued a hunt for 1 item. 1 item skipped: a search for it is still running.",
    );
    expect(note.closest(".visually-hidden")).toBeNull();
    expect(note.getAttribute("role")).toBe("status");
  });

  it("shows the server's error and request id when an action fails", async () => {
    server({
      "POST /items/actions": {
        status: 400,
        body: apiError("invalid", "until must be in the future.", "req-77"),
      },
    });
    renderFindings();
    await grid();
    fireEvent.click(screen.getByLabelText("Select all loaded items"));
    expect(screen.getByText("4 selected")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Ignore…" }));
    const dialog = await screen.findByRole("dialog");
    fireEvent.click(within(dialog).getByRole("button", { name: "Ignore" }));
    const alert = await within(dialog).findByRole("alert");
    expect(alert.textContent).toContain("until must be in the future.");
    expect(alert.textContent).toContain("req-77");
  });

  it("moves with the arrow keys, toggles with Space and opens the drawer with Enter", async () => {
    server({
      "GET /items/{id}": { status: 404, body: apiError("not_found", "Not found.") },
    });
    renderFindings();
    const g = await grid();
    const first = rowFor("Movie 1 (2020)");
    first.focus();
    fireEvent.keyDown(g, { key: "ArrowDown" });
    await waitFor(() => expect(document.activeElement).toBe(rowFor("Movie 2 (2020)")));
    fireEvent.keyDown(g, { key: " " });
    expect(rowFor("Movie 2 (2020)").getAttribute("aria-selected")).toBe("true");
    fireEvent.keyDown(g, { key: "Enter" });
    await waitFor(() => expect(currentLocation()).toBe("/findings?item=2"));
  });
});

describe("item drawer", () => {
  it("renders the evidence and the evaluation trace from ?item=", async () => {
    server({
      "GET /items/{id}": {
        status: 200,
        body: {
          item: item(1, {
            has_poster: true,
            kinds: ["subtitle"],
            blocked_reason: "extras_not_imported",
          }),
          original_language: { code: "eng", name: "English", raw: "English" },
          target: { id: 1, name: "German household" },
          fix: "Turn on Import Extra Files.",
          warnings: [],
          tags: ["4k"],
          hunt: { state: "idle", attempts: 0 },
          release_check: { running: false, error: null, last: null },
          file: {
            file_id: 1,
            relative_path: "Movie 1 (2020)/Movie.1.mkv",
            release_name: "Movie.1.2020.1080p",
            size: 1_073_741_824,
            quality: { name: "Bluray-1080p", resolution: 1080, source: "bluray" },
            cf_score: 25,
            cutoff_not_met: false,
            release_langs: [],
            audio: [
              { raw: "eng", lang: "eng" },
              { raw: "und", lang: null },
            ],
            embedded_subs: [],
            external_subs: [
              { path: "Movie.1.de.forced.srt", lang: "deu", forced: true, sdh: false },
            ],
          },
          trace: {
            accept: "fail",
            alternatives: [
              {
                result: "fail",
                clauses: [
                  {
                    clause: "audio",
                    mode: "any_of",
                    result: "fail",
                    langs: [{ want: "deu", result: "fail" }],
                  },
                ],
              },
              {
                result: "fail",
                clauses: [
                  {
                    clause: "audio",
                    mode: "any_of",
                    result: "pass",
                    langs: [{ want: "$original=eng", result: "pass", via: "track eng" }],
                  },
                  {
                    clause: "subtitles",
                    mode: "any_of",
                    result: "fail",
                    langs: [{ want: "deu", result: "fail" }],
                  },
                ],
              },
            ],
          },
        },
      },
    });
    renderFindings("/findings?item=1");
    const dialog = await screen.findByRole("dialog", { name: "Movie 1 (2020)" });
    expect(await within(dialog).findByText("Alternative 2:")).toBeTruthy();
    expect(within(dialog).getByText("$original=eng")).toBeTruthy();
    expect(within(dialog).getByText("(track eng)", { exact: false })).toBeTruthy();
    expect(within(dialog).getByText("undetermined")).toBeTruthy();
    expect(within(dialog).getByText("forced")).toBeTruthy();
    expect(within(dialog).getByText("Turn on Import Extra Files.")).toBeTruthy();
    // Where the item lives and what it is judged against are one click away.
    const target = within(dialog).getByRole("link", { name: "German household" });
    expect(target.getAttribute("href")).toBe("/targets/1");
    const inst = within(dialog).getByRole("link", { name: item(1).instance_name });
    expect(inst.getAttribute("href")).toBe(`/instances/${item(1).instance_id}`);
    const poster = within(dialog).getByRole("img", { name: "Poster for Movie 1 (2020)" });
    fireEvent.error(poster);
    expect(within(dialog).getByRole("img", { name: "No poster for Movie 1 (2020)" })).toBeTruthy();
    fireEvent.click(within(dialog).getByRole("button", { name: "Close details" }));
    await waitFor(() => expect(currentLocation()).toBe("/findings"));
  });
  it("leaves no history entry behind when the drawer opened from the list closes", async () => {
    server({ "GET /items/{id}": { status: 200, body: DETAIL } });
    renderFindings("/findings", ["/activity"]);
    await grid();
    fireEvent.click(screen.getByRole("link", { name: "Movie 1 (2020)" }));
    const dialog = await screen.findByRole("dialog", { name: "Movie 1 (2020)" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Close details" }));
    await waitFor(() => expect(currentLocation()).toBe("/findings"));
    fireEvent.click(screen.getByRole("button", { name: "Browser back" }));
    await waitFor(() => expect(currentLocation()).toBe("/activity"));
  });

  it("returns to the linking page on Back after closing a linked drawer", async () => {
    server({ "GET /items/{id}": { status: 200, body: DETAIL } });
    renderFindings("/findings?item=1", ["/activity"]);
    const dialog = await screen.findByRole("dialog", { name: "Movie 1 (2020)" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Close details" }));
    await waitFor(() => expect(currentLocation()).toBe("/findings"));
    expect(screen.queryByRole("dialog")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Browser back" }));
    await waitFor(() => expect(currentLocation()).toBe("/activity"));
  });

  it("does not claim a hunt was queued when the server skipped the item", async () => {
    server({
      "GET /items/{id}": { status: 200, body: DETAIL },
      "POST /items/actions": { status: 200, body: { affected: 0 } },
    });
    renderFindings("/findings?item=1");
    const dialog = await screen.findByRole("dialog", { name: "Movie 1 (2020)" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Hunt now" }));
    expect(
      await within(dialog).findByText("1 item skipped: a search for it is still running."),
    ).toBeTruthy();
    expect(within(dialog).queryByText(/Hunt queued/)).toBeNull();
  });

  it("shows an item ignored forever as such instead of crashing", async () => {
    server({
      "GET /items/{id}": {
        status: 200,
        body: {
          item: item(1, { status: "ignored" }),
          original_language: { code: "eng", name: "English", raw: "English" },
          target: { id: 1, name: "German household" },
          fix: null,
          warnings: [],
          tags: [],
          // The server's "forever": i64::MAX / 2 seconds, far past what a Date holds.
          hunt: { state: "idle", attempts: 0, ignored_until: 4.611686018427388e18 },
          release_check: { running: false, error: null, last: null },
          file: null,
          trace: { accept: "fail", alternatives: [] },
        },
      },
    });
    renderFindings("/findings?item=1");
    const dialog = await screen.findByRole("dialog", { name: "Movie 1 (2020)" });
    const until = await within(dialog).findByText("Ignored until");
    expect(until.nextElementSibling?.textContent).toBe("forever");
  });
  it("explains a file kept on a fallback alternative while the hunt continues", async () => {
    server({
      "GET /items/{id}": {
        status: 200,
        body: {
          item: item(1, { kinds: ["audio"] }),
          original_language: { code: "eng", name: "English", raw: "English" },
          target: { id: 1, name: "German household" },
          fix: null,
          warnings: [],
          tags: [],
          hunt: { state: "idle", attempts: 0 },
          release_check: { running: false, error: null, last: null },
          file: null,
          trace: { accept: "pass", alternatives: [], upgrade_until: 1, preferred: "fail" },
        },
      },
    });
    renderFindings("/findings?item=1");
    const dialog = await screen.findByRole("dialog", { name: "Movie 1 (2020)" });
    const line = await within(dialog).findByText(/Hunting until alternative 1/);
    expect(line.textContent).toMatch(/passes:.*fail/);
  });
});

describe("findings filters", () => {
  it("offers to add an instance when there is none", async () => {
    mockApi({
      "GET /items": { status: 200, body: { items: [], next_cursor: null } },
      "GET /items/facets": {
        status: 200,
        body: { total: 0, status: {}, kind: {}, instance: {}, blocked: 0 },
      },
      "GET /instances": { status: 200, body: [] },
      "GET /languages": { status: 200, body: [] },
    });
    renderFindings();
    const add = await screen.findByRole("link", { name: "Add an instance" });
    expect(add.getAttribute("href")).toBe("/instances?add=1");
  });

  it("sends the URL filters to /items and /items/facets", async () => {
    const api = server();
    renderFindings("/findings?status=violation&kind=audio,subtitle&audio_lacks=deu&sort=-added");
    await grid();
    const [list] = api.find("GET", "/items");
    expect(Object.fromEntries(list?.url.searchParams ?? [])).toEqual({
      status: "violation",
      kind: "audio,subtitle",
      audio_lacks: "deu",
      sort: "-added",
      limit: "100",
    });
    const [facets] = api.find("GET", "/items/facets");
    expect(facets?.url.searchParams.get("sort")).toBeNull();
    expect(screen.getByRole("button", { name: "Remove filter Kind: Subtitles" })).toBeTruthy();
  });

  it("writes filter changes back into the URL", async () => {
    server();
    renderFindings("/findings?kind=audio");
    await grid();
    fireEvent.click(screen.getByRole("button", { name: "Remove filter Kind: Audio" }));
    await waitFor(() => expect(currentLocation()).toBe("/findings"));
    fireEvent.change(screen.getByLabelText("Sort"), { target: { value: "-title" } });
    await waitFor(() => expect(currentLocation()).toBe("/findings?sort=-title"));
    fireEvent.click(screen.getByLabelText("Group by series"));
    await waitFor(() => expect(currentLocation()).toBe("/findings?sort=-title&group=series"));
  });
});

describe("group by series", () => {
  it("adds collapsible series and season headers between episode rows", () => {
    const ep = (id: number, series: number, season: number) =>
      item(id, {
        media: "episode",
        title: `Show ${series}`,
        series_arr_id: series,
        season,
        episode: id,
      });
    const items = [ep(1, 1, 1), ep(2, 1, 1), ep(3, 1, 2), ep(4, 2, 1), item(5)];
    const types = buildEntries(items, true, new Set()).map((e) => e.type);
    expect(types).toEqual([
      "series",
      "season",
      "item",
      "item",
      "season",
      "item",
      "series",
      "season",
      "item",
      "item",
    ]);
    const collapsed = buildEntries(items, true, new Set(["s:1:1"])).map((e) => e.type);
    expect(collapsed).toEqual(["series", "series", "season", "item", "item"]);
  });

  it("keeps a shift-click range out of a collapsed series", async () => {
    const ep = (id: number, series: number) =>
      item(id, {
        media: "episode",
        title: `Show ${series}`,
        series_arr_id: series,
        season: 1,
        episode: id,
      });
    mockApi({
      "GET /items": {
        status: 200,
        body: { items: [ep(1, 1), ep(2, 2), ep(3, 2), ep(4, 3)], next_cursor: null },
      },
      "GET /items/facets": { status: 200, body: FACETS },
      "GET /instances": { status: 200, body: [] },
      "GET /languages": { status: 200, body: [] },
    });
    renderFindings("/findings?group=series");
    const table = await grid();
    const show2 = within(table)
      .getAllByRole("row")
      .find((r) => r.getAttribute("aria-level") === "1" && r.textContent?.includes("Show 2"));
    if (!show2) throw new Error("no Show 2 header");
    fireEvent.click(show2);
    expect(show2.getAttribute("aria-expanded")).toBe("false");
    fireEvent.click(screen.getByLabelText(/^Select Show 1/));
    fireEvent.click(screen.getByLabelText(/^Select Show 3/), { shiftKey: true });
    expect(screen.getByText("2 selected")).toBeTruthy();
  });

  it("shows each series and season once when the sort interleaves their episodes", () => {
    const ep = (id: number, series: number, season: number) =>
      item(id, { media: "episode", title: `Show ${series}`, series_arr_id: series, season });
    // Sorted by date added: series 1 and 2 and their seasons alternate.
    const items = [ep(1, 1, 1), ep(2, 2, 1), item(3), ep(4, 1, 2), ep(5, 2, 1), ep(6, 1, 1)];
    const entries = buildEntries(items, true, new Set());
    const keys = entries.map((e) => e.key);
    expect(new Set(keys).size).toBe(keys.length);
    expect(
      entries.map((e) => (e.type === "item" ? e.item.id : e.type === "series" ? e.title : e.key)),
    ).toEqual(["Show 1", "s:1:1:1", 1, 6, "s:1:1:2", 4, "Show 2", "s:1:2:1", 2, 5, 3]);
    const series = entries.filter((e) => e.type === "series");
    expect(series.map((e) => e.count)).toEqual([3, 2]);
  });
});
