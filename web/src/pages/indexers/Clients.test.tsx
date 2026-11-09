import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { indexer } from "../../test/fixtures";
import { mockApi } from "../../test/mockApi";
import { renderPage } from "../../test/render";
import { ClientsPage } from "./ClientsPage";

const client = (over: Record<string, unknown> = {}) => ({
  id: 4,
  name: "cross-seed",
  enabled: true,
  indexer_ids: [1],
  categories: [2000],
  min_seeders: 3,
  requests_per_minute: 60,
  grabs_per_day: 20,
  grabs_today: 2,
  queries_per_day: 500,
  queries_today: 12,
  created_at: 1,
  rotated_at: null,
  last_used_at: null,
  path: "/torznab/client/4",
  ...over,
});

describe("client keys page", () => {
  it("lists clients with what they may do, and never a key", async () => {
    mockApi({
      "GET /client-keys": {
        status: 200,
        body: [
          client(),
          client({
            id: 5,
            name: "autobrr",
            enabled: false,
            indexer_ids: [],
            categories: [],
            grabs_per_day: null,
          }),
        ],
      },
      "GET /indexers": { status: 200, body: [indexer()] },
    });
    renderPage(<ClientsPage />);
    const list = await screen.findByRole("list", { name: "Client list" });
    expect(within(list).getByText("cross-seed")).toBeTruthy();
    expect(within(list).getByText(/1 indexer · categories 2000/)).toBeTruthy();
    expect(
      within(list).getByText(/2 of 20 downloads today · 12 of 500 searches today/),
    ).toBeTruthy();
    expect(within(list).getByText("Off")).toBeTruthy();
    expect(within(list).getByText("All indexers")).toBeTruthy();
    expect(within(list).getAllByText("Never used")).toHaveLength(2);
  });

  it("creates a client, checks the fields, and shows the key once", async () => {
    const api = mockApi({
      "GET /client-keys": { status: 200, body: [] },
      "GET /indexers": { status: 200, body: [indexer()] },
      "POST /client-keys": { status: 201, body: { client: client(), key: "KEY-SHOWN-ONCE" } },
    });
    renderPage(<ClientsPage />);
    fireEvent.click(
      (await screen.findAllByRole("button", { name: /Add client/ }))[0] as HTMLElement,
    );
    const dialog = await screen.findByRole("dialog");
    fireEvent.change(within(dialog).getByLabelText("Requests per minute"), {
      target: { value: "0" },
    });
    fireEvent.click(within(dialog).getByRole("button", { name: "Create key" }));
    expect(await within(dialog).findByText("1–600.")).toBeTruthy();
    expect(within(dialog).getByText("1–64 characters.")).toBeTruthy();
    expect(api.find("POST", "/client-keys")).toHaveLength(0);

    fireEvent.change(within(dialog).getByLabelText("Name"), { target: { value: "cross-seed" } });
    fireEvent.change(within(dialog).getByLabelText("Requests per minute"), {
      target: { value: "30" },
    });
    fireEvent.change(within(dialog).getByLabelText(/^Searches per day/), {
      target: { value: "0" },
    });
    fireEvent.click(within(dialog).getByRole("button", { name: "Create key" }));
    expect(await within(dialog).findByText("1–1,000,000, or empty.")).toBeTruthy();
    expect(api.find("POST", "/client-keys")).toHaveLength(0);
    fireEvent.change(within(dialog).getByLabelText(/^Searches per day/), {
      target: { value: "400" },
    });
    fireEvent.change(within(dialog).getByLabelText(/^Categories/), {
      target: { value: "2000, 5000" },
    });
    fireEvent.click(within(dialog).getByRole("checkbox", { name: "NZBs" }));
    fireEvent.click(within(dialog).getByRole("button", { name: "Create key" }));
    await waitFor(() => expect(api.find("POST", "/client-keys")).toHaveLength(1));
    expect(api.find("POST", "/client-keys")[0]?.body).toEqual({
      name: "cross-seed",
      enabled: true,
      indexer_ids: [1],
      categories: [2000, 5000],
      min_seeders: 0,
      requests_per_minute: 30,
      queries_per_day: 400,
    });
    const key = await screen.findByText("KEY-SHOWN-ONCE");
    expect(key.closest("dialog")?.textContent ?? "").toContain("/torznab/client/4/");
  });

  it("gives the address below the base path predatarr serves under", async () => {
    const base = document.createElement("base");
    base.href = "/predatarr/";
    document.head.prepend(base);
    try {
      mockApi({
        "GET /client-keys": { status: 200, body: [] },
        "GET /indexers": { status: 200, body: [indexer()] },
        "POST /client-keys": { status: 201, body: { client: client(), key: "KEY-SHOWN-ONCE" } },
      });
      renderPage(<ClientsPage />);
      fireEvent.click(
        (await screen.findAllByRole("button", { name: /Add client/ }))[0] as HTMLElement,
      );
      const dialog = await screen.findByRole("dialog");
      fireEvent.change(within(dialog).getByLabelText("Name"), { target: { value: "cross-seed" } });
      fireEvent.click(within(dialog).getByRole("checkbox", { name: "NZBs" }));
      fireEvent.click(within(dialog).getByRole("button", { name: "Create key" }));
      const key = await screen.findByText("KEY-SHOWN-ONCE");
      expect(key.closest("dialog")?.textContent ?? "").toContain(
        `${window.location.origin}/predatarr/torznab/client/4/`,
      );
    } finally {
      base.remove();
    }
  });

  it("makes a new key and deletes a client only after a confirmation", async () => {
    const api = mockApi({
      "GET /client-keys": { status: 200, body: [client()] },
      "GET /indexers": { status: 200, body: [indexer()] },
      "POST /client-keys/{id}/rotate": { status: 200, body: { client: client(), key: "NEW-KEY" } },
      "DELETE /client-keys/{id}": { status: 204 },
    });
    renderPage(<ClientsPage />);
    fireEvent.click(await screen.findByRole("button", { name: "New key for cross-seed" }));
    fireEvent.click(await screen.findByRole("button", { name: "Make a new key" }));
    expect(await screen.findByText("NEW-KEY")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Done" }));

    fireEvent.click(await screen.findByRole("button", { name: "Delete cross-seed" }));
    expect(api.find("DELETE", "/client-keys/4")).toHaveLength(0);
    fireEvent.click(await screen.findByRole("button", { name: "Delete client" }));
    await waitFor(() => expect(api.find("DELETE", "/client-keys/4")).toHaveLength(1));
  });
  it("drops deleted indexers from a key before saving, and says so", async () => {
    const api = mockApi({
      "GET /client-keys": { status: 200, body: [client({ indexer_ids: [1, 9] })] },
      "GET /indexers": { status: 200, body: [indexer()] },
      "PUT /client-keys/{id}": { status: 204 },
    });
    renderPage(<ClientsPage />);
    const list = await screen.findByRole("list", { name: "Client list" });
    expect(await within(list).findByText(/1 indexer \(1 deleted\)/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Edit cross-seed" }));
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByText(/1 deleted indexer is no longer on this key/)).toBeTruthy();
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(api.find("PUT", "/client-keys/4")).toHaveLength(1));
    expect(api.find("PUT", "/client-keys/4")[0]?.body).toMatchObject({ indexer_ids: [1] });
  });

  it("warns when every indexer of a key was deleted", async () => {
    mockApi({
      "GET /client-keys": { status: 200, body: [client({ indexer_ids: [9] })] },
      "GET /indexers": { status: 200, body: [indexer()] },
    });
    renderPage(<ClientsPage />);
    const list = await screen.findByRole("list", { name: "Client list" });
    expect(await within(list).findByText(/No indexers: all deleted/)).toBeTruthy();
    expect(within(list).queryByText("All indexers")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Edit cross-seed" }));
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByText(/reaches no indexer now/)).toBeTruthy();
    expect(within(dialog).getByText(/opens all enabled indexers/)).toBeTruthy();
  });
});
