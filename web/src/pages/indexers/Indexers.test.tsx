import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { indexer, instance } from "../../test/fixtures";
import { apiError, mockApi } from "../../test/mockApi";
import { IndexersCard } from "../instances/IndexersCard";
import { renderApp, renderPage } from "../../test/render";
import { CachePage } from "./CachePage";
import { ImportPage } from "./ImportPage";
import { IndexerForm } from "./IndexerForm";
import { IndexersPage } from "./IndexersPage";
import { SyncPage } from "./SyncPage";

const KEY = "UPSTREAM-SECRET-KEY";

const link = (over = {}) => ({
  indexer_id: 1,
  instance_id: 1,
  enabled: true,
  categories: [],
  enable_rss: true,
  enable_auto: true,
  enable_interactive: true,
  min_seeders: 1,
  priority: null,
  tags: [],
  arr_indexer_id: null,
  last_synced_at: null,
  last_sync_error: null,
  proxy_path: "/torznab/1/1",
  ...over,
});

describe("navigation", () => {
  it("keeps hunting and indexer management in separate groups", async () => {
    mockApi({
      "GET /auth/me": { status: 200, body: { kind: "user", name: "admin" } },
      "GET /instances": { status: 200, body: [] },
      "GET /stats": { status: 200, body: [] },
    });
    renderApp("/");
    const hunting = await screen.findByRole("group", { name: "Hunting" });
    const indexers = screen.getByRole("group", { name: "Indexers" });
    const system = screen.getByRole("group", { name: "System" });
    const names = (g: HTMLElement) =>
      within(g)
        .getAllByRole("link")
        .map((l) => l.textContent);
    expect(names(hunting)).toEqual([
      "Dashboard",
      "Findings",
      "Targets",
      "Activity",
      "History",
      "Downloads",
      "Upcoming",
      "Discovery",
    ]);
    expect(names(indexers)).toEqual([
      "Indexers",
      "Index sync",
      "Cache and health",
      "Statistics",
      "Language titles",
    ]);
    expect(names(system)).toEqual(["Instances", "Logs", "Settings"]);
  });
});

describe("indexers page", () => {
  it("lists indexers with their health and never shows a key", async () => {
    mockApi({
      "GET /indexers": {
        status: 200,
        body: [
          indexer({ links: [link()], last_ok_at: 100 }),
          indexer({
            id: 2,
            name: "Tracker",
            protocol: "torrent",
            state: "disabled",
            last_error: "indexer_auth_failed",
          }),
          indexer({
            id: 3,
            name: "Backup",
            state: "degraded",
            last_error: "indexer_error",
            backoff_until: 4_000_000_000,
          }),
          indexer({ id: 4, name: "Off", enabled: false }),
        ],
      },
    });
    renderPage(<IndexersPage />);
    const list = await screen.findByRole("list", { name: "Indexer list" });
    expect(within(list).getAllByRole("listitem")).toHaveLength(4);
    expect(within(list).getByText("Used by 1 instance")).toBeTruthy();
    expect(within(list).getByText("Disabled")).toBeTruthy();
    expect(within(list).getByText(/The indexer refused the API key\. Replace it/)).toBeTruthy();
    expect(within(list).getByText("Backing off")).toBeTruthy();
    expect(within(list).getByText("Switched off")).toBeTruthy();
    expect(document.body.textContent).not.toContain(KEY);
  });

  it("explains an empty list and offers to add the first indexer", async () => {
    mockApi({ "GET /indexers": { status: 200, body: [] } });
    renderPage(<IndexersPage />);
    expect(await screen.findByText("No indexers yet")).toBeTruthy();
  });

  it("opens the Prowlarr import from a button, not the sidebar", async () => {
    mockApi({
      "GET /auth/me": { status: 200, body: { kind: "user", name: "admin" } },
      "GET /instances": { status: 200, body: [] },
      "GET /stats": { status: 200, body: [] },
      "GET /indexers": { status: 200, body: [] },
    });
    renderApp("/indexers");
    const sidebar = await screen.findByRole("group", { name: "Indexers" });
    expect(within(sidebar).queryByRole("link", { name: /Prowlarr/ })).toBeNull();
    fireEvent.click(await screen.findByRole("link", { name: "Import from Prowlarr" }));
    expect(await screen.findByRole("heading", { level: 1, name: "Prowlarr import" })).toBeTruthy();
  });

  it("adds an indexer: validates first, sends the key once, refreshes the list", async () => {
    let created = false;
    const api = mockApi({
      "GET /indexers": () => ({ status: 200, body: created ? [indexer()] : [] }),
      "POST /indexers": () => {
        created = true;
        return { status: 201, body: indexer() };
      },
    });
    renderPage(<IndexersPage />);
    const [add] = await screen.findAllByRole("button", { name: "Add indexer" });
    fireEvent.click(add as HTMLElement);
    const dialog = await screen.findByRole("dialog");
    const key = within(dialog).getByLabelText<HTMLInputElement>("Indexer API key");
    expect(key.type).toBe("password");

    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    expect(await within(dialog).findByText("Enter a name of up to 64 characters.")).toBeTruthy();
    expect(
      within(dialog).getByText("Enter a URL starting with https:// (or http://)."),
    ).toBeTruthy();
    expect(within(dialog).getByText("Enter the indexer's API key.")).toBeTruthy();
    expect(api.find("POST", "/indexers")).toHaveLength(0);

    fireEvent.change(within(dialog).getByLabelText("Name"), { target: { value: "NZBs" } });
    fireEvent.change(within(dialog).getByLabelText("Indexer URL"), {
      target: { value: "http://nzbs.lan" },
    });
    expect(within(dialog).getByText(/Plain HTTP needs/)).toBeTruthy();
    fireEvent.click(within(dialog).getByLabelText("Allow plain HTTP"));
    fireEvent.change(key, { target: { value: KEY } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));

    await waitFor(() => expect(api.find("POST", "/indexers")).toHaveLength(1));
    expect(api.find("POST", "/indexers")[0]?.body).toEqual({
      name: "NZBs",
      protocol: "usenet",
      base_url: "http://nzbs.lan",
      api_path: "/api",
      allow_http: true,
      enabled: true,
      priority: 25,
      timeout_s: 20,
      min_interval_ms: 0,
      max_concurrent: 2,
      api_key: KEY,
    });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(await screen.findByRole("list", { name: "Indexer list" })).toBeTruthy();
    expect(document.body.textContent).not.toContain(KEY);
  });

  it("edits without the stored key, tests with it, and asks for the key when the URL moves", async () => {
    const api = mockApi({
      "POST /indexers/test": {
        status: 200,
        body: {
          ok: true,
          caps: {
            modes: ["search", "movie-search"],
            categories: [{ id: 2000, name: "Movies", subs: [] }],
          },
        },
      },
      "PUT /indexers/{id}": { status: 200, body: indexer() },
      "GET /indexers": { status: 200, body: [indexer()] },
    });
    renderPage(<IndexerForm indexer={indexer()} open onOpenChange={() => {}} />);
    const key = screen.getByLabelText<HTMLInputElement>("Indexer API key");
    expect(key.value).toBe("");
    expect(screen.getByText("A key is stored. Enter a new one to replace it.")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Test indexer" }));
    expect(await screen.findByText(/Works · search, movie-search · 1 categories/)).toBeTruthy();
    expect(api.find("POST", "/indexers/test")[0]?.body).toEqual({
      base_url: "https://nzbs.example.com",
      api_path: "/api",
      allow_http: false,
      timeout_s: 20,
      indexer_id: 1,
    });

    fireEvent.change(screen.getByLabelText("Indexer URL"), {
      target: { value: "https://other.example.com" },
    });
    expect(
      screen.queryByText("Changing the URL, API path or protocol needs the API key again."),
    ).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(
      await screen.findByText("Changing the URL, API path or protocol needs the API key again."),
    ).toBeTruthy();
    expect(api.find("PUT", "/indexers/1")).toHaveLength(0);
    fireEvent.click(screen.getByRole("button", { name: "Test indexer" }));
    expect(api.find("POST", "/indexers/test")).toHaveLength(1);
  });

  it("says why it cannot test yet instead of greying the button out", async () => {
    const api = mockApi({ "POST /indexers/test": { status: 200, body: { ok: true } } });
    renderPage(<IndexerForm indexer={null} open onOpenChange={() => {}} />);
    const testButton = screen.getByRole<HTMLButtonElement>("button", { name: "Test indexer" });
    expect(testButton.disabled).toBe(false);
    expect(screen.queryByText("Enter the indexer's API key.")).toBeNull();

    fireEvent.click(testButton);
    expect(screen.getByText("Enter a URL starting with https:// (or http://).")).toBeTruthy();
    expect(screen.getByText("Enter the indexer's API key.")).toBeTruthy();
    expect(screen.getByLabelText("Indexer API key").getAttribute("aria-invalid")).toBe("true");
    // The name does not matter for a test, so it is not marked yet.
    expect(screen.queryByText("Enter a name of up to 64 characters.")).toBeNull();
    expect(api.find("POST", "/indexers/test")).toHaveLength(0);

    fireEvent.change(screen.getByLabelText("Indexer URL"), {
      target: { value: "https://nzbs.example.com" },
    });
    fireEvent.change(screen.getByLabelText("Indexer API key"), { target: { value: KEY } });
    fireEvent.click(testButton);
    await waitFor(() => expect(api.find("POST", "/indexers/test")).toHaveLength(1));
  });

  it("explains why a test failed without echoing the URL", async () => {
    mockApi({
      "POST /indexers/test": {
        status: 200,
        body: {
          ok: false,
          code: "indexer_auth_failed",
          message: "The indexer refused the API key.",
        },
      },
    });
    renderPage(<IndexerForm indexer={indexer()} open onOpenChange={() => {}} />);
    fireEvent.click(screen.getByRole("button", { name: "Test indexer" }));
    expect(await screen.findByText(/refused the API key\. Replace it, then test/)).toBeTruthy();
  });

  it("deletes after a confirmation", async () => {
    const api = mockApi({
      "GET /indexers": { status: 200, body: [indexer()] },
      "DELETE /indexers/{id}": { status: 204 },
    });
    renderPage(<IndexersPage />);
    fireEvent.click(await screen.findByRole("button", { name: "Delete NZBs" }));
    expect(api.find("DELETE", "/indexers/1")).toHaveLength(0);
    fireEvent.click(await screen.findByRole("button", { name: "Delete indexer" }));
    await waitFor(() => expect(api.find("DELETE", "/indexers/1")).toHaveLength(1));
  });

  it("links an indexer to an instance with categories, and unlinks it", async () => {
    const api = mockApi({
      "GET /indexers": { status: 200, body: [indexer({ protocol: "torrent" })] },
      "GET /instances": {
        status: 200,
        body: [
          instance({ id: 1, name: "Movies" }),
          instance({ id: 2, name: "Shows", kind: "sonarr" }),
        ],
      },
      "PUT /instances/{id}/indexers/{indexer_id}": { status: 200, body: link() },
      "DELETE /instances/{id}/indexers/{indexer_id}": { status: 204 },
    });
    renderPage(<IndexersPage />);
    fireEvent.click(await screen.findByRole("button", { name: "Instances for NZBs" }));
    const dialog = await screen.findByRole("dialog");
    expect(await within(dialog).findByText("Movies")).toBeTruthy();
    fireEvent.click(within(dialog).getByRole("button", { name: "Link Movies" }));
    fireEvent.click(await within(dialog).findByLabelText("2040 Movies / HD"));
    fireEvent.change(within(dialog).getByLabelText("Minimum seeders"), { target: { value: "3" } });
    fireEvent.click(within(dialog).getByLabelText("RSS sync"));
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(api.find("PUT", "/instances/1/indexers/1")).toHaveLength(1));
    expect(api.find("PUT", "/instances/1/indexers/1")[0]?.body).toEqual({
      enabled: true,
      categories: [2040],
      enable_rss: false,
      enable_auto: true,
      enable_interactive: true,
      min_seeders: 3,
      tags: [],
    });
  });
});

const SYNC_OFF = {
  level: "off",
  proxy_url: null,
  drift_check_hours: 6,
  purge_before_hunt: true,
  last_run_at: null,
  last_result: null,
};

describe("links between the pages", () => {
  const href = (name: string, root: HTMLElement = document.body) =>
    within(root).getByRole("link", { name }).getAttribute("href");

  it("points an empty indexer list at the sync page", async () => {
    mockApi({ "GET /indexers": { status: 200, body: [] } });
    renderPage(<IndexersPage />);
    await screen.findByText("No indexers yet");
    expect(href("sync page")).toBe("/indexers/sync");
  });

  it("points the link dialog at the sync page", async () => {
    mockApi({
      "GET /indexers": { status: 200, body: [indexer()] },
      "GET /instances": { status: 200, body: [instance({ id: 1, name: "Movies" })] },
    });
    renderPage(<IndexersPage />);
    fireEvent.click(await screen.findByRole("button", { name: "Instances for NZBs" }));
    const dialog = await screen.findByRole("dialog");
    expect(href("sync page", dialog)).toBe("/indexers/sync");
  });

  it("points a sync card at its instance and, with nothing linked, at the indexers", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [instance({ id: 3, name: "Movies" })] },
      "GET /indexers": { status: 200, body: [] },
      "GET /instances/{id}/proxy-key": { status: 200, body: { configured: false } },
      "GET /instances/{id}/indexer-sync": { status: 200, body: SYNC_OFF },
    });
    renderPage(<SyncPage />);
    const card = await screen.findByLabelText("Index sync for Movies");
    expect(await within(card).findByText(/No indexer is linked to Movies/)).toBeTruthy();
    expect(href("Movies", card)).toBe("/instances/3");
    expect(href("Indexers page", card)).toBe("/indexers");
  });
});

describe("link removal", () => {
  it("removes a link only after a confirmation", async () => {
    const api = mockApi({
      "GET /indexers": { status: 200, body: [indexer({ links: [link()] })] },
      "GET /instances": { status: 200, body: [instance({ id: 1, name: "Movies" })] },
      "DELETE /instances/{id}/indexers/{indexer_id}": { status: 204 },
    });
    renderPage(<IndexersPage />);
    fireEvent.click(await screen.findByRole("button", { name: "Instances for NZBs" }));
    const dialog = await screen.findByRole("dialog");
    fireEvent.click(await within(dialog).findByRole("button", { name: "Edit Movies" }));
    fireEvent.click(await within(dialog).findByRole("button", { name: "Remove from Movies" }));
    const confirm = await screen.findByRole("alertdialog", { name: "Remove NZBs from Movies?" });
    expect(within(confirm).getByText(/the next sync deletes its entry in Movies/)).toBeTruthy();
    expect(api.find("DELETE", "/instances/1/indexers/1")).toHaveLength(0);

    fireEvent.click(within(confirm).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    expect(api.find("DELETE", "/instances/1/indexers/1")).toHaveLength(0);

    fireEvent.click(within(dialog).getByRole("button", { name: "Remove from Movies" }));
    const again = await screen.findByRole("alertdialog");
    fireEvent.click(within(again).getByRole("button", { name: "Remove" }));
    await waitFor(() => expect(api.find("DELETE", "/instances/1/indexers/1")).toHaveLength(1));
  });
});

describe("index sync page", () => {
  const base = {
    "GET /instances": { status: 200, body: [instance({ id: 1, name: "Movies" })] },
    "GET /indexers": {
      status: 200,
      body: [indexer({ links: [link({ arr_indexer_id: 12, last_synced_at: 100 })] })],
    },
    "GET /instances/{id}/proxy-key": {
      status: 200,
      body: { configured: true, rotated_at: 100, last_used_at: 200 },
    },
  };

  it("saves the level and the address, validating the address first", async () => {
    const api = mockApi({
      ...base,
      "GET /instances/{id}/indexer-sync": { status: 200, body: SYNC_OFF },
      "PUT /instances/{id}/indexer-sync": {
        status: 200,
        body: { ...SYNC_OFF, level: "full", proxy_url: "http://predatarr:9797" },
      },
    });
    renderPage(<SyncPage />);
    const form = await screen.findByRole("form", { name: "Sync settings for Movies" });
    expect(
      (screen.getByRole("button", { name: "Sync Movies now" }) as HTMLButtonElement).disabled,
    ).toBe(true);
    fireEvent.change(within(form).getByLabelText("Sync level"), { target: { value: "full" } });
    fireEvent.click(within(form).getByRole("button", { name: "Save settings" }));
    expect(await within(form).findByText(/Enter the address, for example/)).toBeTruthy();
    expect(api.find("PUT", "/instances/1/indexer-sync")).toHaveLength(0);
    fireEvent.change(within(form).getByLabelText(/Address of predatarr/), {
      target: { value: "http://predatarr:9797" },
    });
    fireEvent.click(within(form).getByRole("button", { name: "Save settings" }));
    await waitFor(() => expect(api.find("PUT", "/instances/1/indexer-sync")).toHaveLength(1));
    expect(api.find("PUT", "/instances/1/indexer-sync")[0]?.body).toEqual({
      level: "full",
      drift_check_hours: 6,
      purge_before_hunt: true,
      proxy_url: "http://predatarr:9797",
    });
    expect(await screen.findByText("Entry #12")).toBeTruthy();
    expect(screen.getByText("Saved")).toBeTruthy();
    // The next edit is unsaved again.
    const saved = await screen.findByRole("form", { name: "Sync settings for Movies" });
    fireEvent.change(within(saved).getByLabelText(/Check for changes every/), {
      target: { value: "12" },
    });
    expect(screen.queryByText("Saved")).toBeNull();
  });

  it("previews the plan, syncs, and reports a failed entry", async () => {
    const api = mockApi({
      ...base,
      "GET /instances/{id}/indexer-sync": {
        status: 200,
        body: { ...SYNC_OFF, level: "add_remove", proxy_url: "http://predatarr:9797" },
      },
      "GET /instances/{id}/indexer-sync/preview": {
        status: 200,
        body: {
          level: "add_remove",
          in_sync: 1,
          unmanaged: ["ok (Prowlarr)"],
          actions: [
            { action: "create", name: "NZBs (predatarr)", indexer_id: 1, arr_id: null },
            { action: "delete", name: "Old (predatarr)", indexer_id: 9, arr_id: 4 },
          ],
        },
      },
      "POST /instances/{id}/indexer-sync": {
        status: 200,
        body: {
          created: 0,
          updated: 0,
          deleted: 1,
          failed: 1,
          entries: [
            {
              name: "NZBs (predatarr)",
              action: "create",
              ok: false,
              error: "Query successful, but no results in the configured categories",
            },
            { name: "Old (predatarr)", action: "delete", ok: true, error: null },
          ],
        },
      },
    });
    renderPage(<SyncPage />);
    fireEvent.click(await screen.findByRole("button", { name: "Preview the sync of Movies" }));
    const plan = await screen.findByRole("table", { name: "Planned changes" });
    expect(within(plan).getByText("NZBs (predatarr)")).toBeTruthy();
    expect(within(plan).getByText("Remove")).toBeTruthy();
    expect(
      screen.getByText(/Not made by predatarr, so never touched: ok \(Prowlarr\)/),
    ).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Sync Movies now" }));
    const result = await screen.findByText(/Added 0, updated 0, removed 1, 1 failed/);
    expect(result).toBeTruthy();
    expect(screen.getByText(/no results in the configured categories/)).toBeTruthy();
    expect(api.find("POST", "/instances/1/indexer-sync")[0]?.body).toEqual({
      confirm_deletes: false,
    });
  });

  it("asks for a confirmation when a sync would remove most entries", async () => {
    let calls = 0;
    const api = mockApi({
      ...base,
      "GET /instances/{id}/indexer-sync": {
        status: 200,
        body: { ...SYNC_OFF, level: "full", proxy_url: "http://predatarr:9797" },
      },
      "POST /instances/{id}/indexer-sync": () => {
        calls += 1;
        return calls === 1
          ? { status: 409, body: apiError("sync_confirm_required", "x") }
          : { status: 200, body: { created: 0, updated: 0, deleted: 5, failed: 0, entries: [] } };
      },
    });
    renderPage(<SyncPage />);
    fireEvent.click(await screen.findByRole("button", { name: "Sync Movies now" }));
    const confirm = await screen.findByRole("button", { name: "Confirm and remove" });
    expect(screen.getByText(/would delete most of the entries/)).toBeTruthy();
    fireEvent.click(confirm);
    expect(await screen.findByText(/removed 5/)).toBeTruthy();
    expect(api.find("POST", "/instances/1/indexer-sync").map((c) => c.body)).toEqual([
      { confirm_deletes: false },
      { confirm_deletes: true },
    ]);
  });

  it("waits for unsaved settings before previewing or syncing", async () => {
    let stored = { ...SYNC_OFF, proxy_url: "http://predatarr:9797" };
    const api = mockApi({
      ...base,
      "GET /instances/{id}/indexer-sync": () => ({ status: 200, body: stored }),
      "PUT /instances/{id}/indexer-sync": (c) => {
        stored = { ...stored, ...(c.body as object) };
        return { status: 200, body: stored };
      },
      "GET /instances/{id}/indexer-sync/preview": {
        status: 200,
        body: { level: "full", in_sync: 1, unmanaged: [], actions: [] },
      },
    });
    renderPage(<SyncPage />);
    const form = await screen.findByRole("form", { name: "Sync settings for Movies" });
    const button = (name: string) => screen.getByRole<HTMLButtonElement>("button", { name });
    const preview = () => button("Preview the sync of Movies");
    const sync = () => button("Sync Movies now");
    expect(sync().disabled).toBe(true);
    expect(screen.getByText("Choose a level other than Off to sync.")).toBeTruthy();

    // Full in the form, Off on the server: neither button may act on the old settings.
    fireEvent.change(within(form).getByLabelText("Sync level"), { target: { value: "full" } });
    expect(preview().disabled).toBe(true);
    expect(sync().disabled).toBe(true);
    expect(screen.getByText(/Save the settings first/)).toBeTruthy();
    expect(screen.queryByText("Choose a level other than Off to sync.")).toBeNull();

    // Back to what is saved: nothing is pending.
    fireEvent.change(within(form).getByLabelText("Sync level"), { target: { value: "off" } });
    expect(preview().disabled).toBe(false);
    expect(screen.queryByText(/Save the settings first/)).toBeNull();

    fireEvent.change(within(form).getByLabelText("Sync level"), { target: { value: "full" } });
    fireEvent.click(within(form).getByRole("button", { name: "Save settings" }));
    await waitFor(() => expect(sync().disabled).toBe(false));
    expect(preview().disabled).toBe(false);
    expect(screen.queryByText(/Save the settings first/)).toBeNull();
    fireEvent.click(preview());
    await waitFor(() =>
      expect(api.find("GET", "/instances/1/indexer-sync/preview")).toHaveLength(1),
    );
  });

  it("shows a rotated proxy key once and never loads it again", async () => {
    const api = mockApi({
      ...base,
      "GET /instances/{id}/indexer-sync": { status: 200, body: SYNC_OFF },
      "POST /instances/{id}/proxy-key/rotate": {
        status: 200,
        body: { proxy_key: "k".repeat(64), rotated_at: 300 },
      },
    });
    renderPage(<SyncPage />);
    expect(await screen.findByText(/Key created .*last used/)).toBeTruthy();
    expect(document.body.textContent).not.toContain("k".repeat(64));
    fireEvent.click(screen.getByRole("button", { name: "Rotate the key of Movies" }));
    fireEvent.click(await screen.findByRole("button", { name: "Rotate key" }));
    expect(await screen.findByText("k".repeat(64))).toBeTruthy();
    expect(api.find("POST", "/instances/1/proxy-key/rotate")).toHaveLength(1);
  });
});

describe("cache page", () => {
  it("shows the cache and empties a selection", async () => {
    const api = mockApi({
      "GET /cache": {
        status: 200,
        body: { entries: 12, bytes: 2048, max_bytes: 1073741824, hits: 40 },
      },
      "GET /indexers": {
        status: 200,
        body: [indexer(), indexer({ id: 2, name: "Tracker", state: "degraded" })],
      },
      "POST /cache/purge": { status: 200, body: { removed: 3 } },
    });
    renderPage(<CachePage />);
    const stats = await screen.findByLabelText("Cache size");
    expect(within(stats).getByText("12")).toBeTruthy();
    expect(within(stats).getByText("40")).toBeTruthy();
    expect(within(stats).getByText("of 1.0 GB allowed")).toBeTruthy();
    expect(await screen.findByText("Backing off")).toBeTruthy();
    expect(screen.getAllByText(/Queries today: 0 \(no limit\)/).length).toBe(2);

    fireEvent.change(screen.getByLabelText("Indexer"), { target: { value: "2" } });
    fireEvent.change(screen.getByLabelText("Kind"), { target: { value: "search" } });
    fireEvent.click(screen.getByRole("button", { name: "Empty selection" }));
    fireEvent.click(await screen.findByRole("button", { name: "Empty" }));
    expect(await screen.findByText("Removed 3")).toBeTruthy();
    expect(api.find("POST", "/cache/purge")[0]?.body).toEqual({ indexer_id: 2, kind: "search" });
  });
});

describe("instance page card", () => {
  it("only summarises the indexers and points to their pages", async () => {
    mockApi({
      "GET /instances/{id}/indexers": {
        status: 200,
        body: [link({ arr_indexer_id: 4 }), link({ indexer_id: 2, enabled: false })],
      },
      "GET /instances/{id}/indexer-sync": {
        status: 200,
        body: { ...SYNC_OFF, level: "add_remove", proxy_url: "http://predatarr:9797" },
      },
    });
    renderPage(<IndexersCard inst={instance({ id: 1, name: "Movies" })} />);
    expect(await screen.findByText(/1 indexer linked, 1 in the instance/)).toBeTruthy();
    expect(screen.getByText("add and remove")).toBeTruthy();
    expect(screen.getByRole("link", { name: "Manage indexers" }).getAttribute("href")).toBe(
      "/indexers",
    );
    expect(screen.getByRole("link", { name: "Index sync" }).getAttribute("href")).toBe(
      "/indexers/sync",
    );
    expect(screen.queryByRole("button")).toBeNull();
  });
});

describe("limits, proxy and tags", () => {
  it("shows what was spent today", async () => {
    mockApi({
      "GET /indexers": {
        status: 200,
        body: [
          indexer({
            queries_per_day: 100,
            queries_today: 12,
            grabs_per_day: 20,
            grabs_today: 3,
            proxy_url_set: true,
          }),
        ],
      },
    });
    renderPage(<IndexersPage />);
    expect(
      await screen.findByText(/Today: 12 of 100 queries · 3 of 20 downloads · through a proxy/),
    ).toBeTruthy();
  });

  it("sends the limits and the proxy, and checks them first", async () => {
    const api = mockApi({
      "POST /indexers": { status: 201, body: indexer() },
      "GET /indexers": { status: 200, body: [] },
    });
    renderPage(<IndexerForm indexer={null} open onOpenChange={() => {}} />);
    fireEvent.change(screen.getByLabelText("Name"), { target: { value: "NZBs" } });
    fireEvent.change(screen.getByLabelText("Indexer URL"), {
      target: { value: "https://nzbs.example.com" },
    });
    fireEvent.change(screen.getByLabelText("Indexer API key"), { target: { value: KEY } });
    fireEvent.change(screen.getByLabelText("Queries per day"), { target: { value: "0" } });
    fireEvent.change(screen.getByLabelText("Requests at once"), { target: { value: "11" } });
    fireEvent.change(screen.getByLabelText("Proxy for this indexer"), {
      target: { value: "ftp://p" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(await screen.findAllByText(/A whole number from 1 to 1000000/)).toHaveLength(1);
    expect(screen.getByText("A whole number from 1 to 10.")).toBeTruthy();
    expect(
      screen.getByText(/Start with http:\/\/, https:\/\/, socks5:\/\/ or socks5h:\/\//),
    ).toBeTruthy();
    expect(api.find("POST", "/indexers")).toHaveLength(0);

    fireEvent.change(screen.getByLabelText("Queries per day"), { target: { value: "100" } });
    fireEvent.change(screen.getByLabelText("Downloads per day"), { target: { value: "20" } });
    fireEvent.change(screen.getByLabelText("Least time between requests (ms)"), {
      target: { value: "500" },
    });
    fireEvent.change(screen.getByLabelText("Requests at once"), { target: { value: "3" } });
    fireEvent.change(screen.getByLabelText("Proxy for this indexer"), {
      target: { value: "socks5h://u:p@proxy:1080" },
    });
    expect((screen.getByLabelText("Proxy for this indexer") as HTMLInputElement).type).toBe(
      "password",
    );
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(api.find("POST", "/indexers")).toHaveLength(1));
    expect(api.find("POST", "/indexers")[0]?.body).toMatchObject({
      queries_per_day: 100,
      grabs_per_day: 20,
      min_interval_ms: 500,
      max_concurrent: 3,
      proxy_url: "socks5h://u:p@proxy:1080",
    });
  });

  it("keeps a stored proxy unless told to remove it, and never shows it", async () => {
    const api = mockApi({
      "PUT /indexers/{id}": { status: 200, body: indexer() },
      "GET /indexers": { status: 200, body: [] },
    });
    renderPage(
      <IndexerForm indexer={indexer({ proxy_url_set: true })} open onOpenChange={() => {}} />,
    );
    expect((screen.getByLabelText("Proxy for this indexer") as HTMLInputElement).value).toBe("");
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(api.find("PUT", "/indexers/1")).toHaveLength(1));
    expect(api.find("PUT", "/indexers/1")[0]?.body).not.toHaveProperty("proxy_url");
    fireEvent.click(screen.getByLabelText("Remove the proxy"));
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(api.find("PUT", "/indexers/1")).toHaveLength(2));
    expect(api.find("PUT", "/indexers/1")[1]?.body).toMatchObject({ proxy_url: "" });
  });

  it("sends link tags and refuses bad ones", async () => {
    const api = mockApi({
      "GET /indexers": { status: 200, body: [indexer()] },
      "GET /instances": { status: 200, body: [instance({ id: 1, name: "Movies" })] },
      "PUT /instances/{id}/indexers/{indexer_id}": { status: 200, body: link() },
    });
    renderPage(<IndexersPage />);
    fireEvent.click(await screen.findByRole("button", { name: "Instances for NZBs" }));
    const dialog = await screen.findByRole("dialog");
    fireEvent.click(await within(dialog).findByRole("button", { name: "Link Movies" }));
    fireEvent.change(await within(dialog).findByLabelText("Tags"), {
      target: { value: "Bad Tag" },
    });
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    expect(await within(dialog).findByText(/Up to 10 tags of lowercase/)).toBeTruthy();
    expect(api.find("PUT", "/instances/1/indexers/1")).toHaveLength(0);
    fireEvent.change(within(dialog).getByLabelText("Tags"), { target: { value: "usenet, fast" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(api.find("PUT", "/instances/1/indexers/1")).toHaveLength(1));
    expect(api.find("PUT", "/instances/1/indexers/1")[0]?.body).toMatchObject({
      tags: ["usenet", "fast"],
    });
  });
});

describe("prowlarr import page", () => {
  const inventory = {
    portable: 2,
    blocked: 2,
    items: [
      {
        name: "NZBdemo",
        implementation: "Newznab",
        protocol: "usenet",
        portable: true,
        reason: null,
        base_url: "https://api.nzbdemo.test",
        api_path: "/api",
        enabled: true,
        already_added: false,
      },
      {
        name: "NZBs",
        implementation: "Newznab",
        protocol: "usenet",
        portable: true,
        reason: null,
        base_url: "https://nzbs.example.com",
        api_path: "/api",
        enabled: true,
        already_added: true,
      },
      {
        name: "BTN",
        implementation: "BroadcastheNet",
        protocol: "torrent",
        portable: false,
        reason: "native",
        base_url: null,
        api_path: null,
        enabled: false,
        already_added: false,
      },
      {
        name: "Some Tracker",
        implementation: "Cardigann",
        protocol: "torrent",
        portable: false,
        reason: "cardigann",
        base_url: null,
        api_path: null,
        enabled: true,
        already_added: false,
      },
    ],
  };

  it("validates, lists what can move and prefills the form without the key", async () => {
    const api = mockApi({
      "GET /indexers": { status: 200, body: [] },
      "POST /prowlarr/inventory": { status: 200, body: inventory },
    });
    renderPage(<ImportPage />);
    fireEvent.click(screen.getByRole("button", { name: "List Prowlarr's indexers" }));
    expect(await screen.findByText(/Enter Prowlarr's address/)).toBeTruthy();
    expect(api.find("POST", "/prowlarr/inventory")).toHaveLength(0);
    fireEvent.change(screen.getByLabelText("Prowlarr address"), {
      target: { value: "http://prowlarr:9696" },
    });
    fireEvent.change(screen.getByLabelText("Prowlarr API key"), {
      target: { value: "PROWLARR-KEY" },
    });
    fireEvent.click(screen.getByLabelText("Allow plain HTTP"));
    fireEvent.click(screen.getByRole("button", { name: "List Prowlarr's indexers" }));

    expect(await screen.findByText(/2 of 4 can move to predatarr\. 2 cannot/)).toBeTruthy();
    expect(api.find("POST", "/prowlarr/inventory")[0]?.body).toEqual({
      url: "http://prowlarr:9696",
      api_key: "PROWLARR-KEY",
      allow_http: true,
    });
    expect(
      screen.getByLabelText<HTMLInputElement>("Prowlarr API key").value,
      "the key field is cleared",
    ).toBe("");
    const table = screen.getByRole("table", { name: "Indexers in Prowlarr" });
    expect(within(table).getByText(/predatarr cannot reach it/)).toBeTruthy();
    expect(within(table).getByText(/scrapes this site/)).toBeTruthy();
    expect(within(table).getByText("Already added")).toBeTruthy();
    expect(within(table).queryByRole("button", { name: "Add BTN" })).toBeNull();

    fireEvent.click(within(table).getByRole("button", { name: "Add NZBdemo" }));
    const dialog = await screen.findByRole("dialog");
    expect((within(dialog).getByLabelText("Name") as HTMLInputElement).value).toBe("NZBdemo");
    expect((within(dialog).getByLabelText("Indexer URL") as HTMLInputElement).value).toBe(
      "https://api.nzbdemo.test",
    );
    expect((within(dialog).getByLabelText("Indexer API key") as HTMLInputElement).value).toBe("");
  });

  it("explains a refusal", async () => {
    mockApi({
      "GET /indexers": { status: 200, body: [] },
      "POST /prowlarr/inventory": {
        status: 502,
        body: apiError("prowlarr_auth_failed", "Prowlarr rejected the API key."),
      },
    });
    renderPage(<ImportPage />);
    fireEvent.change(screen.getByLabelText("Prowlarr address"), {
      target: { value: "https://prowlarr.example.com" },
    });
    fireEvent.change(screen.getByLabelText("Prowlarr API key"), { target: { value: "x" } });
    fireEvent.click(screen.getByRole("button", { name: "List Prowlarr's indexers" }));
    expect(await screen.findByText("Prowlarr rejected the API key.")).toBeTruthy();
  });
});

// The API's numbers are integers: a decimal would only get "The request is not valid." back.
describe("whole numbers", () => {
  it("marks decimals in the indexer form instead of sending them", async () => {
    const api = mockApi({
      "POST /indexers": { status: 201, body: indexer() },
      "GET /indexers": { status: 200, body: [] },
    });
    renderPage(<IndexerForm indexer={null} open onOpenChange={() => {}} />);
    fireEvent.change(screen.getByLabelText("Name"), { target: { value: "NZBs" } });
    fireEvent.change(screen.getByLabelText("Indexer URL"), {
      target: { value: "https://nzbs.example.com" },
    });
    fireEvent.change(screen.getByLabelText("Indexer API key"), { target: { value: KEY } });
    fireEvent.change(screen.getByLabelText("Priority"), { target: { value: "2.5" } });
    fireEvent.change(screen.getByLabelText("Timeout (seconds)"), { target: { value: "10.5" } });
    fireEvent.change(screen.getByLabelText("Least time between requests (ms)"), {
      target: { value: "" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(await screen.findByText("A whole number from 1 to 50.")).toBeTruthy();
    expect(screen.getByText("A whole number from 5 to 25.")).toBeTruthy();
    expect(screen.getByText("A whole number from 0 to 60000.")).toBeTruthy();
    expect(screen.getByLabelText("Priority").getAttribute("aria-invalid")).toBe("true");
    expect(api.find("POST", "/indexers")).toHaveLength(0);

    fireEvent.change(screen.getByLabelText("Priority"), { target: { value: "3" } });
    fireEvent.change(screen.getByLabelText("Timeout (seconds)"), { target: { value: "10" } });
    fireEvent.change(screen.getByLabelText("Least time between requests (ms)"), {
      target: { value: "0" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(api.find("POST", "/indexers")).toHaveLength(1));
    expect(api.find("POST", "/indexers")[0]?.body).toMatchObject({
      priority: 3,
      timeout_s: 10,
      min_interval_ms: 0,
    });
  });

  it("marks decimals in a link instead of sending them", async () => {
    const api = mockApi({
      "GET /indexers": { status: 200, body: [indexer({ protocol: "torrent" })] },
      "GET /instances": { status: 200, body: [instance({ id: 1, name: "Movies" })] },
      "PUT /instances/{id}/indexers/{indexer_id}": { status: 200, body: link() },
    });
    renderPage(<IndexersPage />);
    fireEvent.click(await screen.findByRole("button", { name: "Instances for NZBs" }));
    const dialog = await screen.findByRole("dialog");
    fireEvent.click(await within(dialog).findByRole("button", { name: "Link Movies" }));
    fireEvent.change(await within(dialog).findByLabelText("Minimum seeders"), {
      target: { value: "1.5" },
    });
    fireEvent.change(within(dialog).getByLabelText("Priority in this instance"), {
      target: { value: "2.5" },
    });
    expect(within(dialog).getByText("A whole number from 0 to 1000.")).toBeTruthy();
    expect(within(dialog).getByText("A whole number from 1 to 50.")).toBeTruthy();
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    expect(api.find("PUT", "/instances/1/indexers/1")).toHaveLength(0);

    fireEvent.change(within(dialog).getByLabelText("Minimum seeders"), { target: { value: "2" } });
    fireEvent.change(within(dialog).getByLabelText("Priority in this instance"), {
      target: { value: "5" },
    });
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(api.find("PUT", "/instances/1/indexers/1")).toHaveLength(1));
    expect(api.find("PUT", "/instances/1/indexers/1")[0]?.body).toMatchObject({
      min_seeders: 2,
      priority: 5,
    });
  });

  it("refuses more link categories than the API takes", async () => {
    const many = Array.from({ length: 65 }, (_, i) => 2000 + i);
    const api = mockApi({
      "GET /indexers": {
        status: 200,
        body: [
          indexer({
            caps: {
              modes: ["search"],
              categories: many.map((id) => ({ id, name: `Cat ${id}`, subs: [] })),
            },
            links: [link({ categories: many })],
          }),
        ],
      },
      "GET /instances": { status: 200, body: [instance({ id: 1, name: "Movies" })] },
      "PUT /instances/{id}/indexers/{indexer_id}": { status: 200, body: link() },
    });
    renderPage(<IndexersPage />);
    fireEvent.click(await screen.findByRole("button", { name: "Instances for NZBs" }));
    const dialog = await screen.findByRole("dialog");
    fireEvent.click(await within(dialog).findByRole("button", { name: "Edit Movies" }));
    expect(
      await within(dialog).findByText("Tick at most 64 categories; 65 are ticked."),
    ).toBeTruthy();
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    expect(api.find("PUT", "/instances/1/indexers/1")).toHaveLength(0);

    fireEvent.click(within(dialog).getByLabelText("2064 Cat 2064"));
    expect(within(dialog).queryByText(/Tick at most 64 categories/)).toBeNull();
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(api.find("PUT", "/instances/1/indexers/1")).toHaveLength(1));
    const body = api.find("PUT", "/instances/1/indexers/1")[0]?.body as { categories: number[] };
    expect(body.categories).toHaveLength(64);
  });

  it("marks a decimal sync interval instead of sending it", async () => {
    const api = mockApi({
      "GET /instances": { status: 200, body: [instance({ id: 1, name: "Movies" })] },
      "GET /indexers": { status: 200, body: [] },
      "GET /instances/{id}/proxy-key": { status: 200, body: { configured: false } },
      "GET /instances/{id}/indexer-sync": { status: 200, body: SYNC_OFF },
      "PUT /instances/{id}/indexer-sync": { status: 200, body: SYNC_OFF },
    });
    renderPage(<SyncPage />);
    const form = await screen.findByRole("form", { name: "Sync settings for Movies" });
    fireEvent.change(within(form).getByLabelText(/Check for changes every/), {
      target: { value: "1.5" },
    });
    fireEvent.click(within(form).getByRole("button", { name: "Save settings" }));
    expect(await within(form).findByText("A whole number from 1 to 168.")).toBeTruthy();
    expect(api.find("PUT", "/instances/1/indexer-sync")).toHaveLength(0);
  });
});
