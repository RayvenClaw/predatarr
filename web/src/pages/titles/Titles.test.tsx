import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { useNavigate } from "react-router";
import { describe, expect, it } from "vitest";
import { instance, SETTINGS } from "../../test/fixtures";
import { apiError, mockApi } from "../../test/mockApi";
import { currentLocation, renderPage } from "../../test/render";
import { TitlesPage } from "./TitlesPage";

/** The browser's Back button. */
function BackButton() {
  const navigate = useNavigate();
  return <button onClick={() => void navigate(-1)}>Browser back</button>;
}

const value = (el: HTMLElement) => (el as HTMLInputElement | HTMLSelectElement).value;

const on = instance({ settings: { ...SETTINGS, titles_enabled: true } });
const off = instance({ id: 2, name: "Sonarr", kind: "sonarr" });

const item = (over = {}) => ({
  id: 1,
  instance_id: 1,
  kind: "movie",
  title: "The Godfather",
  year: 1972,
  tvdb_id: null,
  tmdb_id: 238,
  imdb_id: 68646,
  alias_count: 1,
  best_title: "Der Pate",
  status: "resolved",
  ...over,
});

const alias = (over = {}) => ({
  id: 10,
  title: "Der Pate",
  source: "imdb",
  role: "official",
  region: "DE",
  blocked: false,
  ...over,
});

const sources = (over = {}) => ({
  items: 2,
  resolved: 1,
  indexed: 2,
  sources: [
    {
      source: "imdb",
      status: "ok",
      last_pass_at: 100,
      last_ok_at: 100,
      last_error: null,
      rows_kept: 5,
      running: false,
    },
    {
      source: "wikidata",
      status: "never",
      last_pass_at: null,
      last_ok_at: null,
      last_error: null,
      rows_kept: 0,
      running: false,
    },
  ],
  ...over,
});

const base = (extra: Parameters<typeof mockApi>[0] = {}) => ({
  "GET /instances": { status: 200, body: [on, off] },
  "GET /titles/sources": { status: 200, body: sources() },
  "GET /titles/renames": { status: 200, body: [] },
  "GET /titles": {
    status: 200,
    body: {
      total: 2,
      items: [
        item(),
        item({ id: 2, title: "The Matrix", alias_count: 0, best_title: null, status: "gap" }),
      ],
    },
  },
  ...extra,
});

describe("language titles page", () => {
  it("shows the sources, the coverage and what is resolved", async () => {
    mockApi(base());
    renderPage(<TitlesPage />);
    const src = await screen.findByRole("list", { name: "Sources" });
    expect(within(src).getByText("IMDb dataset")).toBeTruthy();
    expect(within(src).getByText("Up to date")).toBeTruthy();
    expect(within(src).getByText("Not run yet")).toBeTruthy();
    const items = await screen.findByRole("list", { name: "Items" });
    expect(within(items).getByText("The Godfather (1972)")).toBeTruthy();
    expect(within(items).getByText("Der Pate")).toBeTruthy();
    expect(within(items).getByText("1 alternative title")).toBeTruthy();
    expect(within(items).getByText("No alternative title")).toBeTruthy();
  });

  it("explains a failed source in words and keeps the old titles in view", async () => {
    mockApi(
      base({
        "GET /titles/sources": {
          status: 200,
          body: sources({
            sources: [
              {
                source: "imdb",
                status: "error",
                last_pass_at: 100,
                last_ok_at: 50,
                last_error: "http_503",
                rows_kept: 5,
                running: false,
              },
              {
                source: "wikidata",
                status: "error",
                last_pass_at: 100,
                last_ok_at: null,
                last_error: "http_429",
                rows_kept: 0,
                running: false,
              },
            ],
          }),
        },
      }),
    );
    renderPage(<TitlesPage />);
    expect(
      await screen.findByText(/The host answered 503\. The titles from before are kept\./),
    ).toBeTruthy();
    expect(screen.getByText(/The service asked for fewer requests/)).toBeTruthy();
  });

  it("updates a source on request", async () => {
    const api = mockApi(base({ "POST /titles/refresh": { status: 202 } }));
    renderPage(<TitlesPage />);
    fireEvent.click(await screen.findByRole("button", { name: "Update IMDb dataset now" }));
    await waitFor(() => expect(api.find("POST", "/titles/refresh")).toHaveLength(1));
    expect(api.find("POST", "/titles/refresh")[0]?.body).toEqual({ source: "imdb" });
  });

  it("filters the list by instance, status and text", async () => {
    const api = mockApi(base());
    renderPage(<TitlesPage />);
    await screen.findByRole("list", { name: "Items" });
    const items = screen.getByRole("region", { name: "Library titles" });
    fireEvent.change(within(items).getByLabelText("Show"), { target: { value: "gap" } });
    fireEvent.change(within(items).getByLabelText("Search"), { target: { value: "pate" } });
    fireEvent.change(within(items).getByLabelText("Instance"), { target: { value: "1" } });
    await waitFor(() => {
      const last = api.find("GET", "/titles").at(-1)?.url.searchParams;
      expect(last?.get("status")).toBe("gap");
      expect(last?.get("q")).toBe("pate");
      expect(last?.get("instance_id")).toBe("1");
    });
  });

  it("keeps the filters in the URL; typing replaces the entry, Back restores the last one", async () => {
    const api = mockApi(base());
    renderPage(
      <>
        <BackButton />
        <TitlesPage />
      </>,
      { path: "/titles", route: "/titles", before: ["/indexers"] },
    );
    await screen.findByRole("list", { name: "Items" });
    const items = screen.getByRole("region", { name: "Library titles" });
    fireEvent.change(within(items).getByLabelText("Show"), { target: { value: "gap" } });
    await waitFor(() => expect(currentLocation()).toBe("/titles?status=gap"));
    fireEvent.change(within(items).getByLabelText("Instance"), { target: { value: "1" } });
    await waitFor(() => expect(currentLocation()).toBe("/titles?status=gap&instance=1"));
    fireEvent.change(within(items).getByLabelText("Search"), { target: { value: "pa" } });
    fireEvent.change(within(items).getByLabelText("Search"), { target: { value: "pate " } });
    await waitFor(() => expect(currentLocation()).toBe("/titles?status=gap&instance=1&q=pate"));
    await waitFor(() =>
      expect(api.find("GET", "/titles").at(-1)?.url.searchParams.get("q")).toBe("pate"),
    );

    // The search replaced the instance entry, so one Back undoes both.
    fireEvent.click(screen.getByRole("button", { name: "Browser back" }));
    await waitFor(() => expect(currentLocation()).toBe("/titles?status=gap"));
    expect(value(within(items).getByLabelText("Search"))).toBe("");
    expect(value(within(items).getByLabelText("Instance"))).toBe("");
    expect(value(within(items).getByLabelText("Show"))).toBe("gap");
    await waitFor(() => {
      const last = api.find("GET", "/titles").at(-1)?.url.searchParams;
      expect(last?.get("status")).toBe("gap");
      expect(last?.has("q")).toBe(false);
      expect(last?.has("instance_id")).toBe(false);
    });
    fireEvent.click(screen.getByRole("button", { name: "Browser back" }));
    await waitFor(() => expect(currentLocation()).toBe("/titles"));
    fireEvent.click(screen.getByRole("button", { name: "Browser back" }));
    await waitFor(() => expect(currentLocation()).toBe("/indexers"));
  });

  it("labels the search box and hints at what it searches", async () => {
    mockApi(base());
    renderPage(<TitlesPage />);
    const items = await screen.findByRole("region", { name: "Library titles" });
    const box = within(items).getByRole("searchbox", { name: "Search" });
    expect(box.getAttribute("placeholder")).toBe("Search titles…");
  });

  it("reads the filters from the URL on load and drops the ones it does not know", async () => {
    const api = mockApi(base());
    const { unmount } = renderPage(<TitlesPage />, {
      path: "/titles?instance=1&status=gap&q=pate",
      route: "/titles",
    });
    const items = await screen.findByRole("region", { name: "Library titles" });
    await within(within(items).getByLabelText("Instance")).findByRole("option", { name: "Radarr" });
    expect(value(within(items).getByLabelText("Instance"))).toBe("1");
    expect(value(within(items).getByLabelText("Show"))).toBe("gap");
    expect(value(within(items).getByLabelText("Search"))).toBe("pate");
    await waitFor(() => expect(api.find("GET", "/titles")).toHaveLength(1));
    const first = api.find("GET", "/titles")[0]?.url.searchParams;
    expect(first?.get("instance_id")).toBe("1");
    expect(first?.get("status")).toBe("gap");
    expect(first?.get("q")).toBe("pate");
    unmount();

    const again = mockApi(base());
    renderPage(<TitlesPage />, { path: "/titles?instance=-3&status=all", route: "/titles" });
    await screen.findByRole("list", { name: "Items" });
    const query = again.find("GET", "/titles")[0]?.url.searchParams;
    expect(query?.has("instance_id")).toBe(false);
    expect(query?.has("status")).toBe(false);
  });

  it("pages through a long list by offset, past the server's 200 limit", async () => {
    const total = 230;
    const api = mockApi(
      base({
        "GET /titles": (call) => {
          const limit = Number(call.url.searchParams.get("limit") ?? 50);
          const offset = Number(call.url.searchParams.get("offset") ?? 0);
          // The server's bounds (src/http/routes/titles.rs).
          if (!(limit >= 1 && limit <= 200)) return { status: 400, body: apiError("invalid") };
          const ids = Array.from(
            { length: Math.max(0, Math.min(limit, total - offset)) },
            (_, i) => offset + i + 1,
          );
          return {
            status: 200,
            body: { total, items: ids.map((id) => item({ id, title: `Movie ${id}`, year: null })) },
          };
        },
      }),
    );
    renderPage(<TitlesPage />);
    // Text queries: role queries over a few hundred rows are slow enough to time out.
    for (const shown of [50, 100, 150, 200]) {
      fireEvent.click(await screen.findByText(`Show more (${shown} of ${total})`));
    }
    expect(await screen.findByText(`Movie ${total}`)).toBeTruthy();
    // The pages already loaded stay, the next one is appended.
    const items = screen.getByText("Movie 1").closest("ul");
    expect(items?.getAttribute("aria-label")).toBe("Items");
    expect(items?.children).toHaveLength(total);
    expect(screen.queryByText(/Show more/)).toBeNull();
    const calls = api.find("GET", "/titles").map((c) => c.url.searchParams);
    expect(calls.map((p) => p.get("offset"))).toEqual([null, "50", "100", "150", "200"]);
    expect(calls.every((p) => p.get("limit") === "50")).toBe(true);
  });

  it("shows an item's titles by source and adds one of the user's own", async () => {
    let detail = { ...item(), aliases: [alias()] };
    const api = mockApi(
      base({
        "GET /titles/{id}": () => ({ status: 200, body: detail }),
        "POST /titles/{id}/aliases": (call) => {
          detail = {
            ...detail,
            aliases: [
              alias({
                id: 11,
                title: (call.body as { title: string }).title,
                source: "manual",
                region: null,
              }),
              ...detail.aliases,
            ],
          };
          return { status: 200, body: detail };
        },
      }),
    );
    renderPage(<TitlesPage />);
    fireEvent.click(await screen.findByRole("button", { name: "Titles of The Godfather" }));
    const dialog = await screen.findByRole("dialog");
    const list = await within(dialog).findByRole("list", { name: "Titles" });
    expect(within(list).getByText("IMDb")).toBeTruthy();
    expect(within(list).getByText("DE")).toBeTruthy();

    fireEvent.change(within(dialog).getByLabelText("Add a title"), {
      target: { value: "Pate, Der" },
    });
    fireEvent.click(within(dialog).getByRole("button", { name: "Add title" }));
    expect(await within(dialog).findByText("Yours")).toBeTruthy();
    expect(api.find("POST", "/titles/1/aliases")[0]?.body).toEqual({ title: "Pate, Der" });
  });

  it("blocks a fetched title after a confirmation, and deletes the user's own", async () => {
    const api = mockApi(
      base({
        "GET /titles/{id}": {
          status: 200,
          body: {
            ...item(),
            aliases: [
              alias(),
              alias({ id: 11, title: "Meiner", source: "manual", region: null }),
              alias({ id: 12, title: "Falsch", blocked: true }),
            ],
          },
        },
        "DELETE /titles/{id}/aliases/{alias_id}": { status: 200, body: { ...item(), aliases: [] } },
      }),
    );
    renderPage(<TitlesPage />);
    fireEvent.click(await screen.findByRole("button", { name: "Titles of The Godfather" }));
    const dialog = await screen.findByRole("dialog");
    fireEvent.click(await within(dialog).findByRole("button", { name: "Block Der Pate" }));
    fireEvent.click(await screen.findByRole("button", { name: "Block" }));
    await waitFor(() => expect(api.find("DELETE", "/titles/1/aliases/10")).toHaveLength(1));
    expect(within(dialog).getByRole("button", { name: "Delete Meiner" })).toBeTruthy();
    // A blocked title's button is named for what it does.
    expect(within(dialog).getByRole("button", { name: "Lift block on Falsch" })).toBeTruthy();
  });

  it("shows why a title was refused", async () => {
    mockApi(
      base({
        "POST /titles/{id}/aliases": {
          status: 400,
          body: apiError(
            "invalid",
            "The title is too short or too generic to match releases safely.",
          ),
        },
        "GET /titles/{id}": { status: 200, body: { ...item(), aliases: [] } },
      }),
    );
    renderPage(<TitlesPage />);
    fireEvent.click(await screen.findByRole("button", { name: "Titles of The Godfather" }));
    const dialog = await screen.findByRole("dialog");
    fireEvent.change(await within(dialog).findByLabelText("Add a title"), {
      target: { value: "Die" },
    });
    fireEvent.click(within(dialog).getByRole("button", { name: "Add title" }));
    expect(await within(dialog).findByText(/too short or too generic/)).toBeTruthy();
  });

  it("tries a release name against an instance that uses language titles", async () => {
    const api = mockApi(
      base({
        "POST /titles/match": {
          status: 200,
          body: {
            result: "rename",
            media_id: 1,
            item_title: "The Godfather",
            key: "der pate",
            renamed: "The.Godfather.1972.German.DL-GRP",
            reason: null,
            rewrite: "log",
          },
        },
      }),
    );
    renderPage(<TitlesPage />);
    const tester = await screen.findByRole("region", { name: "Try a release name" });
    const instances = await within(tester).findAllByRole("option");
    expect(instances.map((o) => o.textContent)).toEqual(["Radarr"]);
    fireEvent.change(within(tester).getByLabelText("Release name"), {
      target: { value: "Der.Pate.1972.German.DL-GRP" },
    });
    fireEvent.click(within(tester).getByRole("button", { name: "Check" }));
    expect(await within(tester).findByText("Would be renamed.")).toBeTruthy();
    expect(within(tester).getByText("The.Godfather.1972.German.DL-GRP")).toBeTruthy();
    expect(
      within(tester).getByText(/only recorded, this instance is in look-only mode/),
    ).toBeTruthy();
    expect(api.find("POST", "/titles/match")[0]?.body).toEqual({
      instance_id: 1,
      release_title: "Der.Pate.1972.German.DL-GRP",
    });
  });

  it("tells you to switch the feature on when no instance uses it", async () => {
    mockApi(base({ "GET /instances": { status: 200, body: [off] } }));
    renderPage(<TitlesPage />);
    expect(await screen.findByText(/Switch on “Use language titles”/)).toBeTruthy();
    // The only instance: straight to its settings.
    const link = screen.getByRole("link", { name: "the settings of Sonarr" });
    expect(link.getAttribute("href")).toBe("/instances/2?tab=settings");
  });

  it("points to the instances when several could switch the feature on", async () => {
    mockApi(
      base({
        "GET /instances": {
          status: 200,
          body: [off, instance({ id: 3, name: "Radarr 4K" })],
        },
      }),
    );
    renderPage(<TitlesPage />);
    const link = await screen.findByRole("link", { name: "an instance's settings" });
    expect(link.getAttribute("href")).toBe("/instances");
  });

  it("links the instance of each item and each rename to its page", async () => {
    mockApi(
      base({
        "GET /titles": {
          status: 200,
          body: {
            total: 2,
            items: [item(), item({ id: 2, instance_id: 2, title: "Breaking Bad", kind: "series" })],
          },
        },
        "GET /titles/renames": {
          status: 200,
          body: [
            {
              at: 1_700_000_000,
              instance_id: 2,
              media_id: 2,
              applied: true,
              original: "Breaking.Bad.S01E01-GRP",
              renamed: "Breaking.Bad.S01E01-GRP",
            },
          ],
        },
      }),
    );
    renderPage(<TitlesPage />);
    const items = await screen.findByRole("list", { name: "Items" });
    const href = (el: HTMLElement, name: string) =>
      within(el).getByRole("link", { name }).getAttribute("href");
    await within(items).findByRole("link", { name: "Radarr" });
    expect(href(items, "Radarr")).toBe("/instances/1");
    expect(href(items, "Sonarr")).toBe("/instances/2");
    const renames = await screen.findByRole("list", { name: "Renames" });
    expect(href(renames, "Sonarr")).toBe("/instances/2");
  });

  it("lists the recent renames, real and recorded", async () => {
    mockApi(
      base({
        "GET /titles/renames": {
          status: 200,
          body: [
            {
              at: 1_700_000_000,
              instance_id: 1,
              media_id: 1,
              applied: true,
              original: "Der.Pate.1972-GRP",
              renamed: "The.Godfather.1972-GRP",
            },
            {
              at: 1_700_000_100,
              instance_id: 1,
              media_id: 1,
              applied: false,
              original: "Der.Pate.1972-X",
              renamed: "The.Godfather.1972-X",
            },
          ],
        },
      }),
    );
    renderPage(<TitlesPage />);
    const list = await screen.findByRole("list", { name: "Renames" });
    expect(within(list).getByText("Renamed")).toBeTruthy();
    expect(within(list).getByText("Would rename")).toBeTruthy();
    expect(within(list).getByText("Der.Pate.1972-GRP")).toBeTruthy();
  });
});
