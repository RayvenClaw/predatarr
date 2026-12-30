import { QueryClientProvider } from "@tanstack/react-query";
import { answerDiscard } from "../../test/discard";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { keys } from "../../api/queries";
import { ui } from "../../components/ui";
import { makeQueryClient } from "../../app/App";
import { apiError, mockApi, type Reply } from "../../test/mockApi";
import { instance } from "../../test/fixtures";
import { Link, MemoryRouter, Route, Routes, useNavigate } from "react-router";
import { currentLocation, renderPage } from "../../test/render";
import { stubResizeObserver, watching } from "../../test/resizeObserver";
import { formatDateTime } from "../../lib/format";
import { InstanceDetailPage } from "./InstanceDetailPage";
import { webhookPollMs } from "./WebhookCard";
import { InstanceForm } from "./InstanceForm";
import { InstancesPage } from "./InstancesPage";
import {
  bestUnit,
  clockText,
  offsetText,
  parseClock,
  parseOffset,
  rangeError,
  SETTING_GROUPS,
} from "./settingsSpec";

const INST = instance({ id: 7, name: "Movies" });

/** The browser's Back button. */
function BackButton() {
  const navigate = useNavigate();
  return <button onClick={() => void navigate(-1)}>Browser back</button>;
}

/** Leaves the requests to matching paths unanswered, to see whether they get cancelled. */
function hold(api: ReturnType<typeof mockApi>, path: RegExp) {
  const answer = api.fetch.getMockImplementation();
  if (!answer) throw new Error("mockApi answers through its implementation");
  const held: Request[] = [];
  api.fetch.mockImplementation((input, init) => {
    const req = input instanceof Request ? input : new Request(input, init);
    if (!path.test(new URL(req.url).pathname)) return answer(input, init);
    held.push(req);
    return new Promise<Response>(() => {});
  });
  return held;
}

/** The text of what an element's aria-describedby names, as a screen reader hears it. */
const description = (el: Element) =>
  (el.getAttribute("aria-describedby") ?? "")
    .split(" ")
    .map((id) => document.getElementById(id)?.textContent ?? "")
    .join(" ");

/** What a browser fires on Escape (jsdom has no modal dialogs). */
const pressEscape = (dialog: HTMLElement) =>
  fireEvent(dialog, new Event("cancel", { cancelable: true }));

/** A press on the backdrop lands on the <dialog> itself, outside its box. */
const pressBackdrop = (dialog: HTMLElement) => {
  fireEvent.pointerDown(dialog, { clientX: 5, clientY: 5 });
  fireEvent.click(dialog, { clientX: 5, clientY: 5 });
};

describe("instance form", () => {
  it("drops what was typed on Cancel", () => {
    const close = vi.fn();
    mockApi({});
    render(
      <QueryClientProvider client={makeQueryClient()}>
        <InstanceForm open onOpenChange={close} />
      </QueryClientProvider>,
    );
    fireEvent.change(screen.getByLabelText("Name"), { target: { value: "Movies" } });
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(close).toHaveBeenCalledWith(false);
    expect(screen.getByLabelText<HTMLInputElement>("Name").value).toBe("");
  });

  it("never pre-fills the API key and tests with the stored key via instance_id", async () => {
    const api = mockApi({
      "POST /instances/test": { status: 200, body: { ok: true, version: "5.14.0" } },
    });
    renderPage(<InstanceForm instance={INST} open onOpenChange={() => {}} />);

    const key = screen.getByLabelText<HTMLInputElement>("API key");
    expect(key.value).toBe("");
    expect(key.type).toBe("password");
    expect(screen.getByText(/A key is stored\. Enter a new one to replace it\./)).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Test connection" }));
    expect(await screen.findByText(/Connected · version 5\.14\.0/)).toBeTruthy();

    const [call] = api.find("POST", "/instances/test");
    expect(call?.body).toEqual({
      kind: "radarr",
      base_url: "https://radarr.example.com",
      allow_http: false,
      instance_id: 7,
    });
    expect(call?.body).not.toHaveProperty("api_key");
  });

  it("sends a newly typed key instead of instance_id", async () => {
    const api = mockApi({
      "POST /instances/test": { status: 200, body: { ok: false, message: "Rejected." } },
    });
    renderPage(<InstanceForm instance={INST} open onOpenChange={() => {}} />);
    fireEvent.change(screen.getByLabelText("API key"), { target: { value: "new-key" } });
    fireEvent.click(screen.getByRole("button", { name: "Test connection" }));
    expect(await screen.findByText("Rejected.")).toBeTruthy();
    expect(api.find("POST", "/instances/test")[0]?.body).toEqual({
      kind: "radarr",
      base_url: "https://radarr.example.com",
      allow_http: false,
      api_key: "new-key",
    });
  });

  it("asks for the key again when the URL changes", async () => {
    const api = mockApi({});
    renderPage(<InstanceForm instance={INST} open onOpenChange={() => {}} />);
    fireEvent.change(screen.getByLabelText("Base URL"), {
      target: { value: "https://other.example.com" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Save instance" }));
    expect(await screen.findByText("Changing the URL needs the API key again.")).toBeTruthy();
    expect(api.calls).toHaveLength(0);
  });

  it("PATCHes only the changed fields and surfaces api_key_required", async () => {
    const api = mockApi({
      "PATCH /instances/{id}": {
        status: 400,
        body: apiError("api_key_required", "Changing the URL requires entering the API key again."),
      },
    });
    renderPage(<InstanceForm instance={INST} open onOpenChange={() => {}} />);
    fireEvent.change(screen.getByLabelText("Name"), { target: { value: "Films" } });
    fireEvent.click(screen.getByRole("button", { name: "Save instance" }));
    expect(
      await screen.findByText("Changing the URL requires entering the API key again."),
    ).toBeTruthy();
    expect(api.find("PATCH", "/instances/7")[0]?.body).toEqual({ name: "Films" });
  });

  it("warns about plain HTTP and requires the opt-in", async () => {
    mockApi({});
    renderPage(<InstanceForm open onOpenChange={() => {}} />);
    fireEvent.change(screen.getByLabelText("Base URL"), {
      target: { value: "http://radarr:7878" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Add instance" }));
    expect(await screen.findByText(/Plain HTTP needs/)).toBeTruthy();
    // The warning lands in a live region that was there before the tick, so it is announced.
    const regions = [...document.querySelectorAll("[aria-live]")];
    const http = screen.getByLabelText("Allow plain HTTP");
    expect(description(http)).toBe("");
    fireEvent.click(http);
    const warning = screen.getByText(/sends the API key unencrypted/);
    expect(warning.textContent).toContain("same host or the same Docker network");
    expect(regions).toContain(warning.closest("[aria-live]"));
    // Heard again with the box, not only once as it appears.
    expect(description(http)).toContain("sends the API key unencrypted");
  });

  it("opens on Name when editing, as the kind cannot change", () => {
    mockApi({});
    renderPage(<InstanceForm instance={INST} open onOpenChange={() => {}} />);
    expect(document.activeElement).toBe(screen.getByLabelText("Name"));
  });

  it("keeps a typed draft through a click beside the dialog and asks before Escape drops it", async () => {
    mockApi({ "GET /instances": { status: 200, body: [] } });
    renderPage(<InstancesPage />, { path: "/instances?add=1" });
    const dialog = await screen.findByRole("dialog", { name: "Add an instance" });
    expect(document.activeElement).toBe(within(dialog).getByLabelText("Kind"));
    fireEvent.change(within(dialog).getByLabelText("API key"), { target: { value: "abc" } });
    pressBackdrop(dialog);
    expect(screen.getByRole("dialog")).toBe(dialog);

    pressEscape(dialog);
    answerDiscard("Keep editing");
    expect(screen.getByRole("dialog")).toBe(dialog);
    expect(within(dialog).getByLabelText<HTMLInputElement>("API key").value).toBe("abc");
    pressEscape(dialog);
    answerDiscard("Discard");
    await waitFor(() => expect(currentLocation()).toBe("/instances"));
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("closes an untouched dialog on a click beside it", async () => {
    mockApi({ "GET /instances": { status: 200, body: [] } });
    renderPage(<InstancesPage />, { path: "/instances?add=1" });
    pressBackdrop(await screen.findByRole("dialog", { name: "Add an instance" }));
    await waitFor(() => expect(currentLocation()).toBe("/instances"));
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("shows a taken name on the Name field", async () => {
    mockApi({
      "POST /instances": {
        status: 409,
        body: apiError("name_taken", "An instance with this name exists."),
      },
    });
    renderPage(<InstanceForm open onOpenChange={() => {}} />);
    const name = screen.getByLabelText("Name");
    fireEvent.change(name, { target: { value: "Movies" } });
    fireEvent.change(screen.getByLabelText("Base URL"), {
      target: { value: "https://radarr.example.com" },
    });
    fireEvent.change(screen.getByLabelText("API key"), { target: { value: "abc" } });
    fireEvent.click(screen.getByRole("button", { name: "Add instance" }));
    await waitFor(() => expect(name.getAttribute("aria-invalid")).toBe("true"));
    expect(document.activeElement).toBe(name);
    expect(description(name)).toContain("An instance with this name exists.");
    expect(screen.queryByRole("alert")).toBeNull();
    fireEvent.change(name, { target: { value: "Films" } });
    expect(name.getAttribute("aria-invalid")).toBeNull();
  });

  it("takes focus to Name again when another save finds the name taken", async () => {
    const api = mockApi({
      "POST /instances": {
        status: 409,
        body: apiError("name_taken", "An instance with this name exists."),
      },
    });
    renderPage(<InstanceForm open onOpenChange={() => {}} />);
    const name = screen.getByLabelText("Name");
    const key = screen.getByLabelText("API key");
    const add = screen.getByRole("button", { name: "Add instance" });
    fireEvent.change(name, { target: { value: "Movies" } });
    fireEvent.change(screen.getByLabelText("Base URL"), {
      target: { value: "https://radarr.example.com" },
    });
    fireEvent.change(key, { target: { value: "abc" } });
    add.focus();
    fireEvent.click(add);
    await waitFor(() => expect(document.activeElement).toBe(name));
    // Only the key changes before the next try: the same 409 must still be heard.
    key.focus();
    fireEvent.change(key, { target: { value: "abcd" } });
    add.focus();
    fireEvent.click(add);
    await waitFor(() => expect(api.find("POST", "/instances")).toHaveLength(2));
    await waitFor(() => expect(document.activeElement).toBe(name));
    expect(description(name)).toContain("An instance with this name exists.");
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("drops a field's server error once the next save answers otherwise", async () => {
    let calls = 0;
    mockApi({
      "PATCH /instances/{id}": () =>
        ++calls === 1
          ? { status: 400, body: apiError("api_key_required", "Enter the API key again.") }
          : { status: 409, body: apiError("name_taken", "An instance with this name exists.") },
    });
    renderPage(<InstanceForm instance={INST} open onOpenChange={() => {}} />);
    const name = screen.getByLabelText("Name");
    const key = screen.getByLabelText("API key");
    fireEvent.change(name, { target: { value: "Films" } });
    fireEvent.click(screen.getByRole("button", { name: "Save instance" }));
    await waitFor(() => expect(key.getAttribute("aria-invalid")).toBe("true"));
    expect(document.activeElement).toBe(key);
    // Neither the key nor the URL changes, so only the next answer can clear the key's error.
    fireEvent.click(screen.getByLabelText("Allow plain HTTP"));
    fireEvent.click(screen.getByRole("button", { name: "Save instance" }));
    await waitFor(() => expect(name.getAttribute("aria-invalid")).toBe("true"));
    expect(key.getAttribute("aria-invalid")).toBeNull();
    expect(description(key)).not.toContain("Enter the API key again.");
  });

  it("says why it cannot test yet instead of greying the button out", async () => {
    const api = mockApi({
      "POST /instances/test": { status: 200, body: { ok: true, version: "5.14.0" } },
    });
    renderPage(<InstanceForm open onOpenChange={() => {}} />);
    const testButton = screen.getByRole<HTMLButtonElement>("button", { name: "Test connection" });
    expect(testButton.disabled).toBe(false);
    fireEvent.click(testButton);
    expect(screen.getByText("Enter a URL starting with https:// (or http://).")).toBeTruthy();
    expect(screen.getByLabelText("API key").getAttribute("aria-invalid")).toBe("true");
    // The name does not matter for a test, so it is not marked yet.
    expect(screen.queryByText("Enter a name.")).toBeNull();
    expect(api.find("POST", "/instances/test")).toHaveLength(0);

    fireEvent.change(screen.getByLabelText("Base URL"), {
      target: { value: "https://radarr.example.com" },
    });
    fireEvent.change(screen.getByLabelText("API key"), { target: { value: "abc" } });
    fireEvent.click(testButton);
    expect(await screen.findByText(/Connected · version 5\.14\.0/)).toBeTruthy();
    expect(screen.queryByText("Enter a name.")).toBeNull();
  });

  it("creates an instance with every field", async () => {
    const api = mockApi({ "POST /instances": { status: 201, body: INST } });
    let closed = false;
    renderPage(<InstanceForm open onOpenChange={(o) => (closed = !o)} />);
    fireEvent.change(screen.getByLabelText("Kind"), { target: { value: "sonarr" } });
    fireEvent.change(screen.getByLabelText("Name"), { target: { value: "Series" } });
    fireEvent.change(screen.getByLabelText("Base URL"), {
      target: { value: "https://sonarr.example.com" },
    });
    fireEvent.change(screen.getByLabelText("API key"), { target: { value: "abc" } });
    fireEvent.click(screen.getByRole("button", { name: "Add instance" }));
    await waitFor(() => expect(closed).toBe(true));
    expect(api.find("POST", "/instances")[0]?.body).toEqual({
      kind: "sonarr",
      name: "Series",
      base_url: "https://sonarr.example.com",
      api_key: "abc",
      allow_http: false,
    });
  });
});

describe("instances pages", () => {
  it("says the list is loading while its placeholders show", async () => {
    hold(mockApi({}), /\/instances$/);
    renderPage(<InstancesPage />, { path: "/instances" });
    await waitFor(() => expect(screen.getByRole("status").textContent).toBe("Loading…"));
  });

  it("gives the exact time behind an instance's last sync", async () => {
    mockApi({ "GET /instances": { status: 200, body: [INST] } });
    const { container } = renderPage(<InstancesPage />, { path: "/instances" });
    await screen.findByRole("link", { name: "Movies" });
    expect([...container.querySelectorAll("time")].map((t) => t.title)).toEqual([
      formatDateTime(1_700_000_000),
    ]);
  });

  it("keeps the list when a refresh fails", async () => {
    let lists = 0;
    mockApi({
      "GET /instances": () =>
        ++lists === 1 ? { status: 200, body: [INST] } : { status: 502, body: apiError("internal") },
    });
    vi.useFakeTimers({ shouldAdvanceTime: true });
    renderPage(<InstancesPage />, { path: "/instances" });
    expect(await screen.findByRole("link", { name: "Movies" })).toBeTruthy();
    // Without live events the list is polled every 10 s; the second poll starts only once the
    // first has failed.
    await act(() => vi.advanceTimersByTimeAsync(11_000));
    await act(() => vi.advanceTimersByTimeAsync(10_000));
    expect(lists).toBe(3);
    expect(screen.getByRole("link", { name: "Movies" })).toBeTruthy();
    expect(screen.queryByText("Could not load this")).toBeNull();
  });

  it("counts one item as an item", async () => {
    mockApi({ "GET /instances": { status: 200, body: [{ ...INST, items: 1 }] } });
    renderPage(<InstancesPage />, { path: "/instances" });
    expect(await screen.findByText("1 item")).toBeTruthy();
  });

  it("opens the add dialog from ?add=1", async () => {
    mockApi({ "GET /instances": { status: 200, body: [] } });
    renderPage(<InstancesPage />, { path: "/instances?add=1" });
    expect(await screen.findByRole("dialog", { name: "Add an instance" })).toBeTruthy();
  });

  it("opens the add dialog when ?add=1 arrives on the open page, and clears it on close", async () => {
    mockApi({ "GET /instances": { status: 200, body: [] } });
    renderPage(
      <>
        <Link to="/instances?add=1">Add an instance (palette)</Link>
        <InstancesPage />
      </>,
      { path: "/instances" },
    );
    fireEvent.click(screen.getByRole("link", { name: "Add an instance (palette)" }));
    const dialog = await screen.findByRole("dialog", { name: "Add an instance" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Close" }));
    await waitFor(() => expect(currentLocation()).toBe("/instances"));
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("opens the connection dialog from an ?edit=1 link on the open page", async () => {
    mockApi({ "GET /instances": { status: 200, body: [INST] } });
    renderPage(
      <>
        <Link to="/instances/7?edit=1">Update the API key</Link>
        <InstanceDetailPage />
      </>,
      { path: "/instances/7", route: "/instances/:id" },
    );
    await screen.findByRole("heading", { level: 1, name: "Movies" });
    fireEvent.click(screen.getByRole("link", { name: "Update the API key" }));
    expect(await screen.findByRole("dialog", { name: "Edit Movies" })).toBeTruthy();
  });

  it("keeps unsaved settings when switching tabs and back", async () => {
    mockApi({ "GET /instances": { status: 200, body: [INST] } });
    renderPage(<InstanceDetailPage />, {
      path: "/instances/7?tab=settings",
      route: "/instances/:id",
    });
    fireEvent.change(await screen.findByLabelText("Searches per hour"), {
      target: { value: "33" },
    });
    fireEvent.click(screen.getByRole("tab", { name: "Overview" }));
    await waitFor(() => expect(currentLocation()).toBe("/instances/7"));
    fireEvent.click(screen.getByRole("tab", { name: "Settings" }));
    await waitFor(() => expect(currentLocation()).toBe("/instances/7?tab=settings"));
    expect((screen.getByLabelText("Searches per hour") as HTMLInputElement).value).toBe("33");
    expect(screen.getByText("1 unsaved change")).toBeTruthy();
  });

  it("does not carry one instance's unsaved settings over to another", async () => {
    const other = instance({ id: 8, name: "Shows" });
    const api = mockApi({
      "GET /instances": { status: 200, body: [INST, other] },
      "PATCH /instances/{id}": { status: 200, body: other },
    });
    renderPage(
      <>
        <Link to="/instances/8?tab=settings">Shows</Link>
        <InstanceDetailPage />
      </>,
      { path: "/instances/7?tab=settings", route: "/instances/:id" },
    );
    const perHour = await screen.findByLabelText("Searches per hour");
    const original = (perHour as HTMLInputElement).value;
    fireEvent.change(perHour, { target: { value: "33" } });
    expect(screen.getByText("1 unsaved change")).toBeTruthy();
    // Leaving with an unsaved change asks first; here the user goes anyway.
    fireEvent.click(screen.getByRole("link", { name: "Shows" }));
    fireEvent.click(await screen.findByRole("button", { name: "Leave" }));
    await screen.findByRole("heading", { level: 1, name: "Shows" });
    expect((screen.getByLabelText("Searches per hour") as HTMLInputElement).value).toBe(original);
    expect(screen.queryByText("1 unsaved change")).toBeNull();
    expect(api.find("PATCH", "/instances/8")).toHaveLength(0);
  });

  it("opens a new instance's page at once, without a 'not found' first", async () => {
    let lists = 0;
    mockApi({
      // The refetch after the save fails: only what the save put in the cache can show it.
      "GET /instances": () =>
        ++lists === 1 ? { status: 200, body: [] } : { status: 503, body: apiError("internal") },
      "POST /instances": { status: 201, body: INST },
    });
    renderPage(
      <Routes>
        <Route path="/instances" element={<InstancesPage />} />
        <Route path="/instances/:id" element={<InstanceDetailPage />} />
      </Routes>,
      { path: "/instances?add=1" },
    );
    const dialog = await screen.findByRole("dialog", { name: "Add an instance" });
    fireEvent.change(within(dialog).getByLabelText("Name"), { target: { value: "Movies" } });
    fireEvent.change(within(dialog).getByLabelText("Base URL"), {
      target: { value: "https://radarr.example.com" },
    });
    fireEvent.change(within(dialog).getByLabelText("API key"), { target: { value: "abc" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Add instance" }));
    await waitFor(() => expect(currentLocation()).toBe("/instances/7"));
    expect(await screen.findByRole("heading", { level: 1, name: "Movies" })).toBeTruthy();
    await waitFor(() => expect(lists).toBeGreaterThan(1));
    // The failed refresh keeps the page instead of replacing it with an error.
    expect(screen.getByRole("heading", { level: 1, name: "Movies" })).toBeTruthy();
    expect(screen.queryByText("Instance not found")).toBeNull();
  });

  it("stays open while it adds, and does not open an instance it was closed on", async () => {
    const api = mockApi({
      "GET /instances": { status: 200, body: [] },
      "POST /instances": { status: 201, body: INST },
    });
    // The *arr check takes a while: the POST answers when the test says so.
    const reply = api.fetch.getMockImplementation();
    if (!reply) throw new Error("mockApi answers through its implementation");
    let answer: (() => void) | undefined;
    api.fetch.mockImplementation((input, init) => {
      const method = input instanceof Request ? input.method : (init?.method ?? "GET");
      if (method !== "POST") return reply(input, init);
      return new Promise<Response>((r) => (answer = () => r(reply(input, init))));
    });
    renderPage(
      <Routes>
        <Route path="/instances" element={<InstancesPage />} />
        <Route path="/instances/:id" element={<InstanceDetailPage />} />
      </Routes>,
      { path: "/instances?add=1" },
    );
    const dialog = await screen.findByRole("dialog", { name: "Add an instance" });
    fireEvent.change(within(dialog).getByLabelText("Name"), { target: { value: "Movies" } });
    fireEvent.change(within(dialog).getByLabelText("Base URL"), {
      target: { value: "https://radarr.example.com" },
    });
    fireEvent.change(within(dialog).getByLabelText("API key"), { target: { value: "abc" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Add instance" }));
    await waitFor(() => expect(answer).toBeDefined());

    pressEscape(dialog);
    pressBackdrop(dialog);
    fireEvent.click(within(dialog).getByRole("button", { name: "Close" }));
    expect(screen.getByRole("dialog")).toBe(dialog);
    expect(screen.queryByRole("alertdialog")).toBeNull();

    // Chrome closes it regardless on a second Escape; the request goes on.
    fireEvent(dialog, new Event("cancel", { cancelable: false }));
    await waitFor(() => expect(currentLocation()).toBe("/instances"));
    answer?.();
    await waitFor(() => expect(api.find("POST", "/instances")).toHaveLength(1));
    await new Promise((r) => setTimeout(r, 50));
    expect(currentLocation()).toBe("/instances");
  });

  it("deletes an instance without leaving its address in the history", async () => {
    let deleted = false;
    mockApi({
      "GET /instances": () => ({ status: 200, body: deleted ? [] : [INST] }),
      "DELETE /instances/{id}": () => {
        deleted = true;
        return { status: 204 };
      },
    });
    renderPage(
      <>
        <BackButton />
        <Routes>
          <Route path="/instances" element={<InstancesPage />} />
          <Route path="/instances/:id" element={<InstanceDetailPage />} />
        </Routes>
      </>,
      { path: "/instances/7", before: ["/"] },
    );
    fireEvent.click(await screen.findByRole("button", { name: "Delete instance" }));
    const confirm = await screen.findByRole("alertdialog", { name: "Delete “Movies”?" });
    fireEvent.click(within(confirm).getByRole("button", { name: "Delete instance" }));
    await waitFor(() => expect(currentLocation()).toBe("/instances"));
    fireEvent.click(screen.getByRole("button", { name: "Browser back" }));
    await waitFor(() => expect(currentLocation()).toBe("/"));
  });

  it("resets every exhausted item of the instance after a confirmation", async () => {
    const api = mockApi({
      "GET /instances": { status: 200, body: [INST] },
      "GET /hunts": { status: 200, body: [] },
      "POST /instances/{id}/reset-exhausted": { status: 200, body: { affected: 12345 } },
    });
    renderPage(<InstanceDetailPage />, { path: "/instances/7", route: "/instances/:id" });
    fireEvent.click(await screen.findByRole("button", { name: "Reset given-up items" }));
    const confirm = await screen.findByRole("alertdialog", {
      name: "Reset given-up items of “Movies”?",
    });
    expect(api.find("POST", "/instances/7/reset-exhausted")).toHaveLength(0);
    fireEvent.click(within(confirm).getByRole("button", { name: "Reset given-up items" }));
    await waitFor(() =>
      expect(screen.getByText("Reset 12,345 given-up items.").getAttribute("role")).toBe("status"),
    );
    expect(api.find("POST", "/instances/7/reset-exhausted")).toHaveLength(1);
    expect(screen.queryByRole("alertdialog")).toBeNull();
  });

  it("lists the blocked release groups and lets one through again", async () => {
    let blocks = [
      {
        id: 5,
        kind: "movie",
        arr_id: 3,
        title: "Movie 3",
        release_group: "LOOPS",
        imports: 3,
        created_at: 1,
        expires_at: 4_000_000_000,
      },
    ];
    const api = mockApi({
      "GET /instances": { status: 200, body: [INST] },
      "GET /hunts": { status: 200, body: [] },
      "GET /instances/{id}/group-blocks": () => ({
        status: 200,
        body: { total: blocks.length, items: blocks },
      }),
      "DELETE /group-blocks/{id}": () => {
        blocks = [];
        return { status: 204 };
      },
    });
    renderPage(<InstanceDetailPage />, { path: "/instances/7", route: "/instances/:id" });
    const card = await screen.findByRole("region", { name: "Blocked groups" });
    expect(await within(card).findByText("LOOPS")).toBeTruthy();
    const asked = api.find("GET", "/instances/7/group-blocks");
    expect(asked).toHaveLength(1);
    expect(asked[0]?.url.search).toBe("?limit=5&offset=0");
    expect(within(card).queryByRole("navigation")).toBeNull();
    fireEvent.click(within(card).getByRole("button", { name: "Allow again: LOOPS for Movie 3" }));
    await waitFor(() => expect(api.find("DELETE", "/group-blocks/5")).toHaveLength(1));
    expect(await within(card).findByText(/No release group is left out/)).toBeTruthy();
  });

  it("shows the blocked groups five a page, cut by the server", async () => {
    let blocks = Array.from({ length: 11 }, (_, i) => ({
      id: i + 1,
      kind: "movie",
      arr_id: i + 1,
      title: `Movie ${i + 1}`,
      release_group: `grp${i + 1}`,
      imports: 3,
      created_at: 1,
      expires_at: 4_000_000_000,
    }));
    const api = mockApi({
      "GET /instances": { status: 200, body: [INST] },
      "GET /hunts": { status: 200, body: [] },
      "GET /instances/{id}/group-blocks": (call) => {
        const offset = Number(call.url.searchParams.get("offset"));
        const limit = Number(call.url.searchParams.get("limit"));
        return {
          status: 200,
          body: { total: blocks.length, items: blocks.slice(offset, offset + limit) },
        };
      },
      "DELETE /group-blocks/{id}": (_, p) => {
        blocks = blocks.filter((b) => b.id !== Number(p.id));
        return { status: 204 };
      },
    });
    renderPage(<InstanceDetailPage />, { path: "/instances/7", route: "/instances/:id" });
    const card = await screen.findByRole("region", { name: "Blocked groups" });
    const list = await within(card).findByRole("list", { name: "Blocked release groups" });
    const groups = () =>
      within(list)
        .getAllByRole("listitem")
        .map((li) => li.querySelector("strong")?.textContent);
    expect(groups()).toEqual(["grp1", "grp2", "grp3", "grp4", "grp5"]);
    const pager = within(card).getByRole("navigation", { name: "Pages of blocked groups" });
    expect(within(pager).getByText("1–5 of 11")).toBeTruthy();
    const previous = within(pager).getByRole<HTMLButtonElement>("button", { name: "Previous" });
    const next = within(pager).getByRole<HTMLButtonElement>("button", { name: "Next" });
    expect(previous.disabled).toBe(true);

    fireEvent.click(next);
    await within(pager).findByText("6–10 of 11");
    expect(groups()).toEqual(["grp6", "grp7", "grp8", "grp9", "grp10"]);
    fireEvent.click(next);
    await within(pager).findByText("11–11 of 11");
    expect(groups()).toEqual(["grp11"]);
    expect(next.disabled).toBe(true);
    expect(
      api.calls.filter((c) => c.path === "/instances/7/group-blocks").map((c) => c.url.search),
    ).toEqual(["?limit=5&offset=0", "?limit=5&offset=5", "?limit=5&offset=10"]);

    // The only block of the last page is lifted: the card steps back to the page that is last now.
    fireEvent.click(within(card).getByRole("button", { name: "Allow again: grp11 for Movie 11" }));
    await within(card).findByText("6–10 of 10");
    expect(groups()).toEqual(["grp6", "grp7", "grp8", "grp9", "grp10"]);
  });

  it("lists the series ignored on a Sonarr instance, empty ones too, and unignores one", async () => {
    const sonarr = instance({ id: 7, name: "Shows", kind: "sonarr" });
    let ignores = [
      {
        instance_id: 7,
        instance_name: "Shows",
        series_arr_id: 9,
        title: "Empty Show",
        until: null,
        reason: "Not wanted",
        created_at: 1,
        episodes: 0,
      },
      {
        instance_id: 8,
        instance_name: "Other",
        series_arr_id: 4,
        title: "Elsewhere",
        until: null,
        reason: null,
        created_at: 1,
        episodes: 2,
      },
    ];
    const api = mockApi({
      "GET /instances": { status: 200, body: [sonarr] },
      "GET /hunts": { status: 200, body: [] },
      "GET /series-ignores": () => ({ status: 200, body: ignores }),
      "DELETE /instances/{id}/series/{series}/ignore": () => {
        ignores = ignores.filter((i) => i.series_arr_id !== 9);
        return { status: 204 };
      },
    });
    renderPage(<InstanceDetailPage />, { path: "/instances/7", route: "/instances/:id" });
    const card = await screen.findByRole("region", { name: "Ignored series" });
    expect(await within(card).findByText("Empty Show")).toBeTruthy();
    expect(within(card).getByText(/0 episodes now.*for good · Not wanted/)).toBeTruthy();
    // Another instance's series stays off this page.
    expect(within(card).queryByText("Elsewhere")).toBeNull();
    fireEvent.click(within(card).getByRole("button", { name: "Unignore Empty Show" }));
    await waitFor(() => expect(api.find("DELETE", "/instances/7/series/9/ignore")).toHaveLength(1));
    expect(await within(card).findByText(/No series is ignored/)).toBeTruthy();
  });

  it("offers to re-arm the given-up items after the *arr's setup changed, with their count", async () => {
    const api = mockApi({
      "GET /instances": {
        status: 200,
        body: [{ ...INST, setup_change: { at: 1_700_000_000, pending: true, given_up: 42 } }],
      },
      "GET /hunts": { status: 200, body: [] },
      "POST /instances/{id}/reset-exhausted": { status: 200, body: { affected: 42 } },
    });
    renderPage(<InstanceDetailPage />, { path: "/instances/7", route: "/instances/:id" });
    expect(await screen.findByText(/Radarr's setup changed/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Re-arm 42 items" }));
    const confirm = await screen.findByRole("alertdialog", {
      name: "Re-arm 42 items of “Movies”?",
    });
    fireEvent.click(within(confirm).getByRole("button", { name: "Re-arm" }));
    await waitFor(() => expect(api.find("POST", "/instances/7/reset-exhausted")).toHaveLength(1));
  });

  it("says a sync held a far smaller library back, and applies it on request", async () => {
    const api = mockApi({
      "GET /instances": {
        status: 200,
        body: [
          {
            ...INST,
            last_sync: {
              ...INST.last_sync,
              report: {
                items: 0,
                skipped: 0,
                extras_fetched: 0,
                extras_failed: 0,
                failed_series: 0,
                duration_ms: 5,
                version: "5.0",
                held: { returned: 3, stored: 56000, lost_files: 0 },
              },
            },
          },
        ],
      },
      "GET /hunts": { status: 200, body: [] },
      "POST /instances/{id}/accept-library": { status: 202 },
    });
    renderPage(<InstanceDetailPage />, { path: "/instances/7", route: "/instances/:id" });
    expect(
      await screen.findByText(/Radarr returned 3 items, was 56,000; not applied/),
    ).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Apply it now" }));
    await waitFor(() => expect(api.find("POST", "/instances/7/accept-library")).toHaveLength(1));
  });

  it("loads a kept-mounted tab's data on its first visit, not with the page", async () => {
    const api = mockApi({
      "GET /instances": { status: 200, body: [INST] },
      "GET /instances/{id}/assignments": {
        status: 200,
        body: { default_target_id: null, type_defaults: [], overrides: [] },
      },
      "GET /instances/{id}/tags": { status: 200, body: [] },
      "GET /targets": { status: 200, body: [] },
    });
    renderPage(<InstanceDetailPage />, { path: "/instances/7", route: "/instances/:id" });
    await screen.findByRole("heading", { level: 1, name: "Movies" });
    await new Promise((r) => setTimeout(r, 50));
    expect(api.find("GET", "/instances/7/assignments")).toHaveLength(0);
    expect(api.find("GET", "/instances/7/tags")).toHaveLength(0);
    expect(api.find("GET", "/targets")).toHaveLength(0);

    fireEvent.click(screen.getByRole("tab", { name: "Assignments" }));
    expect(await screen.findByLabelText("Default target")).toBeTruthy();
    // Kept mounted from then on: coming back does not load it again.
    fireEvent.click(screen.getByRole("tab", { name: "Overview" }));
    fireEvent.click(screen.getByRole("tab", { name: "Assignments" }));
    await new Promise((r) => setTimeout(r, 50));
    expect(api.find("GET", "/instances/7/assignments")).toHaveLength(1);
    expect(api.find("GET", "/instances/7/tags")).toHaveLength(1);
  });

  it("cancels its sections' requests once nobody shows them", async () => {
    const api = mockApi({
      "GET /instances": { status: 200, body: [INST] },
      "GET /targets": { status: 200, body: [] },
    });
    const held = hold(api, /\/instances\/7\//);
    const view = renderPage(<InstanceDetailPage />, {
      path: "/instances/7",
      route: "/instances/:id",
    });
    await screen.findByRole("heading", { level: 1, name: "Movies" });
    fireEvent.click(screen.getByRole("tab", { name: "Assignments" }));
    fireEvent.click(await screen.findByRole("tab", { name: "Preflight" }));
    const paths = () => held.map((r) => new URL(r.url).pathname.replace(/^.*\/instances\/7/, ""));
    await waitFor(() =>
      expect(paths().sort()).toEqual([
        "/assignments",
        "/group-blocks",
        "/health",
        "/indexer-sync",
        "/indexers",
        "/preflight",
        "/queue-client",
        "/tags",
        "/webhook",
      ]),
    );
    view.unmount();
    expect(held.filter((r) => !r.signal.aborted).map((r) => r.url)).toEqual([]);
  });

  it("words a refused connection test from its code, as the edit dialog does", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [INST] },
      "POST /instances/{id}/test": {
        status: 200,
        body: { ok: false, code: "instance_auth_failed", message: null },
      },
    });
    renderPage(<InstanceDetailPage />, { path: "/instances/7", route: "/instances/:id" });
    const card = (await screen.findByRole("heading", { name: "Connection" }))
      .parentElement as HTMLElement;
    fireEvent.click(within(card).getByRole("button", { name: "Test connection" }));
    expect(await within(card).findByText("Connection failed")).toBeTruthy();
    expect(within(card).getByText("The instance rejected the API key.")).toBeTruthy();
  });

  it("shows only the latest connection action's result, a success too", async () => {
    let patches = 0;
    mockApi({
      "GET /instances": { status: 200, body: [INST] },
      "PATCH /instances/{id}": () =>
        ++patches === 1
          ? { status: 500, body: apiError("internal", "Could not save the instance.") }
          : { status: 200, body: { ...INST, enabled: false } },
      "POST /instances/{id}/test": { status: 200, body: { ok: true, version: "5.14.0" } },
    });
    renderPage(<InstanceDetailPage />, { path: "/instances/7", route: "/instances/:id" });
    const card = (await screen.findByRole("heading", { name: "Connection" }))
      .parentElement as HTMLElement;
    fireEvent.click(within(card).getByRole("button", { name: "Disable instance" }));
    expect(await within(card).findByText("Could not save the instance.")).toBeTruthy();

    fireEvent.click(within(card).getByRole("button", { name: "Test connection" }));
    expect(await within(card).findByText("Connected · version 5.14.0")).toBeTruthy();
    expect(within(card).queryByText("Could not save the instance.")).toBeNull();

    fireEvent.click(within(card).getByRole("button", { name: "Disable instance" }));
    await waitFor(() =>
      expect(within(card).getByRole("status").textContent).toBe("Movies disabled."),
    );
    expect(within(card).queryByText(/Connected/)).toBeNull();
  });

  it("keeps the preflight matrix when a refresh fails", async () => {
    let checks = 0;
    const api = mockApi({
      "GET /instances": { status: 200, body: [INST] },
      "GET /instances/{id}/preflight": () =>
        ++checks === 1
          ? {
              status: 200,
              body: {
                loaded: true,
                warnings: [],
                rows: [
                  {
                    profile_id: 1,
                    profile_name: "HD-1080p",
                    language: "deu",
                    language_name: "German",
                    items: 12,
                    ok: true,
                    reason: null,
                    fix: null,
                    upgrade_allowed: true,
                    cutoff_format_score: 0,
                    language_formats: [],
                  },
                ],
              },
            }
          : { status: 502, body: apiError("internal") },
    });
    renderPage(<InstanceDetailPage />, {
      path: "/instances/7?tab=preflight",
      route: "/instances/:id",
    });
    expect(await screen.findByRole("rowheader", { name: "HD-1080p" })).toBeTruthy();
    // Back on the tab, it refetches; that refresh fails.
    fireEvent.click(screen.getByRole("tab", { name: "Overview" }));
    fireEvent.click(await screen.findByRole("tab", { name: "Preflight" }));
    await waitFor(() => expect(api.find("GET", "/instances/7/preflight")).toHaveLength(2));
    await new Promise((r) => setTimeout(r, 50));
    expect(screen.getByRole("rowheader", { name: "HD-1080p" })).toBeTruthy();
    expect(screen.queryByText("Could not load this")).toBeNull();
  });

  it("links an instance to its findings", async () => {
    mockApi({ "GET /instances": { status: 200, body: [{ ...INST, items: 12 }] } });
    renderPage(<InstanceDetailPage />, { path: "/instances/7", route: "/instances/:id" });
    const link = await screen.findByRole("link", { name: "Show its findings" });
    expect(link.getAttribute("href")).toBe("/findings?instance=7");
  });

  it("turns a whole feature off from its switch, leaving its settings read-only", async () => {
    const api = mockApi({
      "GET /instances": { status: 200, body: [INST] },
      "PATCH /instances/{id}": { status: 200, body: INST },
    });
    renderPage(<InstanceDetailPage />, {
      path: "/instances/7?tab=settings",
      route: "/instances/:id",
    });
    const nav = await screen.findByRole("navigation", { name: "Settings sections" });
    expect(within(nav).getByRole("button", { name: "Hunting On" })).toBeTruthy();
    expect(within(nav).getByRole("button", { name: "Download manager Off" })).toBeTruthy();
    const batch = screen.getByLabelText("Hunt missing files") as HTMLInputElement;
    expect(batch.matches(":disabled")).toBe(false);

    fireEvent.click(screen.getByLabelText("Hunt for missing items and upgrades"));
    expect(batch.matches(":disabled")).toBe(true);
    expect(within(nav).getByRole("button", { name: "Hunting Off" })).toBeTruthy();
    expect(screen.getByText(/Hunting is off: no searches/)).toBeTruthy();
    // Schedule and retries are part of hunting.
    fireEvent.click(await screen.findByRole("button", { name: "Show all settings" }));
    expect(screen.getByLabelText("Attempts before giving up").matches(":disabled")).toBe(true);

    // Switching the download manager on starts it as "propose", the mode that acts only on approval.
    fireEvent.click(screen.getByLabelText("Manage the download queue"));
    // A switch with a field of its own, as this one has, is still one change.
    expect(screen.getByText("2 unsaved changes")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Save settings" }));
    await waitFor(() => expect(api.find("PATCH", "/instances/7")).toHaveLength(1));
    expect(api.find("PATCH", "/instances/7")[0]?.body).toEqual({
      settings: { hunting_enabled: false, queue_mode: "propose" },
    });
  });

  describe("switching off a section that wrote into the *arr", () => {
    const ON = { ...INST, settings: { ...INST.settings, delay_mode: "auto" } };
    async function switchOff(managed: boolean, remove: Reply = { status: 200, body: {} }) {
      let stored = ON;
      const api = mockApi({
        "GET /instances": () => ({ status: 200, body: [stored] }),
        "GET /instances/{id}/delay": { status: 200, body: { managed } },
        "PATCH /instances/{id}": () => {
          stored = INST;
          return { status: 200, body: INST };
        },
        "POST /instances/{id}/delay/remove": remove,
      });
      renderPage(<InstanceDetailPage />, {
        path: "/instances/7?tab=settings",
        route: "/instances/:id",
      });
      fireEvent.click(await screen.findByLabelText("Manage the delay profile"));
      fireEvent.click(screen.getByRole("button", { name: "Save settings" }));
      return api;
    }
    const SENT = { settings: { delay_mode: "off" } };

    it("saves at once when nothing is there", async () => {
      const api = await switchOff(false);
      await waitFor(() => expect(api.find("PATCH", "/instances/7")).toHaveLength(1));
      expect(api.find("PATCH", "/instances/7")[0]?.body).toEqual(SENT);
      expect(screen.queryByRole("dialog", { name: /Keep what predatarr wrote/ })).toBeNull();
    });

    it("keeps it when asked to, and saves", async () => {
      const api = await switchOff(true);
      const dialog = await screen.findByRole("dialog", { name: /Keep what predatarr wrote/ });
      expect(api.find("PATCH", "/instances/7")).toHaveLength(0);
      fireEvent.click(within(dialog).getByRole("button", { name: "Keep it" }));
      await waitFor(() => expect(api.find("PATCH", "/instances/7")).toHaveLength(1));
      expect(api.find("POST", "/instances/7/delay/remove")).toHaveLength(0);
    });

    it("saves, then removes it", async () => {
      const api = await switchOff(true);
      const dialog = await screen.findByRole("dialog", { name: /Keep what predatarr wrote/ });
      expect(within(dialog).getByText("predatarr's delay profile")).toBeTruthy();
      fireEvent.click(within(dialog).getByRole("button", { name: "Remove it" }));
      await waitFor(() => expect(api.find("POST", "/instances/7/delay/remove")).toHaveLength(1));
      expect(api.find("PATCH", "/instances/7")[0]?.body).toEqual(SENT);
      expect(await screen.findByText(/what predatarr wrote removed/)).toBeTruthy();
    });

    it("changes nothing on Cancel", async () => {
      const api = await switchOff(true);
      const dialog = await screen.findByRole("dialog", { name: /Keep what predatarr wrote/ });
      fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
      await waitFor(() =>
        expect(screen.queryByRole("dialog", { name: /Keep what predatarr wrote/ })).toBeNull(),
      );
      expect(api.find("PATCH", "/instances/7")).toHaveLength(0);
    });

    it("says so when the settings saved but the removal failed", async () => {
      await switchOff(true, { status: 502, body: { error: { code: "arr_rejected" } } });
      const dialog = await screen.findByRole("dialog", { name: /Keep what predatarr wrote/ });
      fireEvent.click(within(dialog).getByRole("button", { name: "Remove it" }));
      expect(await screen.findByText(/could not be removed/)).toBeTruthy();
    });
  });

  it('leaves "off" to a section\'s switch, in every mode select', async () => {
    const settings = {
      ...INST.settings,
      queue_mode: "propose",
      filter_mode: "log",
      formats_mode: "propose",
      delay_mode: "auto",
    };
    mockApi({ "GET /instances": { status: 200, body: [{ ...INST, settings }] } });
    renderPage(<InstanceDetailPage />, {
      path: "/instances/7?tab=settings",
      route: "/instances/:id",
    });
    await screen.findByLabelText("Full sync every");
    const off = screen
      .getAllByRole("option")
      .map((o) => o.textContent)
      .filter((t) => ["Off", "Pass them on", "Write nothing"].includes(t ?? ""));
    expect(off).toEqual([]);
  });

  it("restores the saved mode when a switch goes off and on again", async () => {
    const settings = { ...INST.settings, filter_mode: "on", queue_mode: "auto" };
    mockApi({ "GET /instances": { status: 200, body: [{ ...INST, settings }] } });
    renderPage(<InstanceDetailPage />, {
      path: "/instances/7?tab=settings",
      route: "/instances/:id",
    });
    for (const name of ["Filter releases", "Manage the download queue"]) {
      fireEvent.click(await screen.findByLabelText(name));
      fireEvent.click(screen.getByLabelText(name));
    }
    // Nothing to save: a phone lets the bar rest at the form's end.
    expect(screen.getByText("No changes").parentElement?.hasAttribute("data-idle")).toBe(true);
  });

  it("drops a wrong value when its section goes off, so it cannot hold Save back", async () => {
    const api = mockApi({
      "GET /instances": { status: 200, body: [INST] },
      "PATCH /instances/{id}": { status: 200, body: INST },
    });
    renderPage(<InstanceDetailPage />, {
      path: "/instances/7?tab=settings",
      route: "/instances/:id",
    });
    fireEvent.change(await screen.findByLabelText("Searches per hour"), { target: { value: "0" } });
    expect(screen.getByText("Fix 1 field before saving")).toBeTruthy();
    fireEvent.click(screen.getByLabelText("Hunt for missing items and upgrades"));
    expect(screen.getByLabelText<HTMLInputElement>("Searches per hour").value).toBe(
      String(INST.settings.hourly_search_cap),
    );
    fireEvent.click(screen.getByRole("button", { name: "Save settings" }));
    await waitFor(() => expect(api.find("PATCH", "/instances/7")).toHaveLength(1));
    expect(api.find("PATCH", "/instances/7")[0]?.body).toEqual({
      settings: { hunting_enabled: false },
    });
  });

  it("says never for a retry time of 0, not 0 s", async () => {
    const settings = { ...INST.settings, exhausted_retry_after: 0 };
    mockApi({ "GET /instances": { status: 200, body: [{ ...INST, settings }] } });
    renderPage(<InstanceDetailPage />, {
      path: "/instances/7?tab=settings",
      route: "/instances/:id",
    });
    fireEvent.click(await screen.findByRole("button", { name: "Show all settings" }));
    expect(screen.getByText("0 (never) – 365 days · now never")).toBeTruthy();
  });

  it("says why no tag rule can be added when every tag has one", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [INST] },
      "GET /instances/{id}/assignments": {
        status: 200,
        body: {
          default_target_id: null,
          overrides: [{ tag_id: 1, target_id: null }],
        },
      },
      "GET /instances/{id}/tags": { status: 200, body: [{ id: 1, label: "anime" }] },
      "GET /targets": { status: 200, body: [] },
    });
    renderPage(<InstanceDetailPage />, {
      path: "/instances/7?tab=assignments",
      route: "/instances/:id",
    });
    expect(await screen.findByText("Every tag has a rule.")).toBeTruthy();
  });

  it("offers a retry when the webhook cannot be loaded", async () => {
    const api = mockApi({
      "GET /instances": { status: 200, body: [INST] },
      "GET /instances/{id}/webhook": { status: 500, body: apiError("internal", "Boom.") },
    });
    renderPage(<InstanceDetailPage />, { path: "/instances/7", route: "/instances/:id" });
    const card = await screen.findByRole("region", { name: "Webhook" });
    const heading = await within(card).findByText("Could not load the webhook");
    const before = api.find("GET", "/instances/7/webhook").length;
    fireEvent.click(
      within(heading.parentElement as HTMLElement).getByRole("button", { name: "Retry" }),
    );
    await waitFor(() =>
      expect(api.find("GET", "/instances/7/webhook").length).toBeGreaterThan(before),
    );
  });

  it("offers only the settings the instance's kind has", async () => {
    mockApi({ "GET /instances": { status: 200, body: [INST] } });
    const page = renderPage(<InstanceDetailPage />, {
      path: "/instances/7?tab=settings",
      route: "/instances/:id",
    });
    fireEvent.click(await screen.findByRole("button", { name: "Show all settings" }));
    expect(screen.getByLabelText("Set a Radarr profile's Language to Any")).toBeTruthy();
    expect(screen.queryByLabelText("Search a whole season from")).toBeNull();
    expect(screen.queryByLabelText("Fix the rest of mostly done series first")).toBeNull();
    page.unmount();

    const sonarr = instance({ id: 7, name: "Shows", kind: "sonarr" });
    mockApi({ "GET /instances": { status: 200, body: [sonarr] } });
    renderPage(<InstanceDetailPage />, {
      path: "/instances/7?tab=settings",
      route: "/instances/:id",
    });
    expect(await screen.findByLabelText("Search a whole season from")).toBeTruthy();
    expect(screen.getByLabelText("Fix the rest of mostly done series first")).toBeTruthy();
    expect(screen.queryByLabelText("Set a Radarr profile's Language to Any")).toBeNull();
  });

  it("keeps an edit made while a save was running", async () => {
    let finish: (reply: Reply) => void = () => {};
    mockApi({
      "GET /instances": { status: 200, body: [INST] },
      "PATCH /instances/{id}": () => new Promise<Reply>((r) => (finish = r)),
    });
    renderPage(<InstanceDetailPage />, {
      path: "/instances/7?tab=settings",
      route: "/instances/:id",
    });
    fireEvent.click(await screen.findByRole("button", { name: "Show all settings" }));
    const attempts = screen.getByLabelText<HTMLInputElement>("Attempts before giving up");
    fireEvent.change(attempts, { target: { value: "5" } });
    fireEvent.click(screen.getByRole("button", { name: "Save settings" }));
    await act(() => new Promise((r) => setTimeout(r, 20)));
    const wait = screen.getByLabelText<HTMLInputElement>("Attempts before giving up");
    fireEvent.change(wait, { target: { value: "6" } });
    await act(async () => {
      finish({
        status: 200,
        body: { ...INST, settings: { ...INST.settings, max_attempts: 5 } },
      });
      await new Promise((r) => setTimeout(r, 20));
    });
    expect(screen.getByLabelText<HTMLInputElement>("Attempts before giving up").value).toBe("6");
    expect(screen.getByText("1 unsaved change")).toBeTruthy();
  });

  it("shows the main settings first, every one on request, and remembers the choice", async () => {
    mockApi({ "GET /instances": { status: 200, body: [INST] } });
    const page = renderPage(<InstanceDetailPage />, {
      path: "/instances/7?tab=settings",
      route: "/instances/:id",
    });
    await screen.findByLabelText("Full sync every");
    expect(screen.queryByLabelText("Attempts before giving up")).toBeNull();
    // A group holding only fine-tuning is left out whole.
    expect(screen.queryByRole("group", { name: "Retries" })).toBeNull();
    expect(
      screen.getByText(/Showing the main settings; \d+ fine-tuning settings hidden\./),
    ).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Show all settings" }));
    expect(screen.getByLabelText("Attempts before giving up")).toBeTruthy();
    expect(screen.getByRole("group", { name: "Retries" })).toBeTruthy();
    page.unmount();

    renderPage(<InstanceDetailPage />, {
      path: "/instances/7?tab=settings",
      route: "/instances/:id",
    });
    expect(await screen.findByLabelText("Attempts before giving up")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Show only the main settings" }));
    expect(screen.queryByLabelText("Attempts before giving up")).toBeNull();
  });

  it("PATCHes only changed settings, in seconds", async () => {
    const api = mockApi({
      "GET /instances": { status: 200, body: [INST] },
      "PATCH /instances/{id}": { status: 200, body: INST },
    });
    renderPage(<InstanceDetailPage />, {
      path: "/instances/7?tab=settings",
      route: "/instances/:id",
    });
    const field = await screen.findByLabelText("Full sync every");
    expect((field as HTMLInputElement).value).toBe("1");
    const group = field.parentElement as HTMLElement;
    fireEvent.change(within(group).getByLabelText("Unit"), { target: { value: "hours" } });
    fireEvent.change(field, { target: { value: "12" } });
    fireEvent.click(await screen.findByRole("button", { name: "Show all settings" }));
    fireEvent.change(screen.getByLabelText("Attempts before giving up"), {
      target: { value: "50" },
    });
    expect(await screen.findByText("Use 1 – 20.")).toBeTruthy();
    const save = screen.getByRole("button", { name: "Save settings" }) as HTMLButtonElement;
    expect(save.getAttribute("aria-disabled")).toBe("true");
    fireEvent.change(screen.getByLabelText("Attempts before giving up"), {
      target: { value: "5" },
    });
    fireEvent.click(save);
    await waitFor(() => expect(api.find("PATCH", "/instances/7")).toHaveLength(1));
    expect(api.find("PATCH", "/instances/7")[0]?.body).toEqual({
      settings: { full_sync_interval: 43_200, max_attempts: 5 },
    });
  });

  it("picks title languages from a searchable list of every supported one", async () => {
    const titled = instance({
      id: 7,
      name: "Movies",
      settings: { ...INST.settings, titles_enabled: true },
    });
    const api = mockApi({
      "GET /instances": { status: 200, body: [titled] },
      "GET /titles/languages": {
        status: 200,
        body: [
          { code: "en", name: "English" },
          { code: "fr", name: "French" },
          { code: "de", name: "German" },
          { code: "ja", name: "Japanese" },
          { code: "ko", name: "Korean" },
        ],
      },
      "PATCH /instances/{id}": { status: 200, body: titled },
    });
    renderPage(<InstanceDetailPage />, {
      path: "/instances/7?tab=settings",
      route: "/instances/:id",
    });
    const picker = await screen.findByRole("combobox", { name: "Title languages" });
    const chips = () =>
      within(screen.getByRole("list", { name: "Selected for Title languages" }))
        .getAllByRole("listitem")
        .map((li) => li.textContent?.replace("✕", "").trim());
    await waitFor(() => expect(chips()).toEqual(["German de", "English en", "Japanese ja"]));

    fireEvent.change(picker, { target: { value: "fre" } });
    const options = within(screen.getByRole("listbox", { name: "Title languages" }));
    expect(options.getAllByRole("option").map((o) => o.textContent)).toEqual(["Frenchfr"]);
    fireEvent.keyDown(picker, { key: "Enter" });
    fireEvent.click(screen.getByRole("button", { name: "Remove German" }));
    expect(chips()).toEqual(["English en", "Japanese ja", "French fr"]);

    // Taking a change back leaves nothing to save.
    fireEvent.click(screen.getByRole("button", { name: "Remove French" }));
    fireEvent.change(picker, { target: { value: "de" } });
    fireEvent.keyDown(picker, { key: "Enter" });
    fireEvent.click(screen.getByRole("button", { name: "Remove English" }));
    fireEvent.click(screen.getByRole("button", { name: "Remove Japanese" }));
    fireEvent.change(picker, { target: { value: "en" } });
    fireEvent.keyDown(picker, { key: "Enter" });
    fireEvent.change(picker, { target: { value: "ja" } });
    fireEvent.keyDown(picker, { key: "Enter" });
    expect(chips()).toEqual(["German de", "English en", "Japanese ja"]);
    expect(screen.getByText("No changes")).toBeTruthy();

    // An empty list cannot be saved.
    for (const name of ["German", "English", "Japanese"])
      fireEvent.click(screen.getByRole("button", { name: `Remove ${name}` }));
    expect(description(picker)).toContain("Pick at least one language.");
    const save = screen.getByRole("button", { name: "Save settings" }) as HTMLButtonElement;
    expect(save.getAttribute("aria-disabled")).toBe("true");

    fireEvent.change(picker, { target: { value: "kor" } });
    fireEvent.keyDown(picker, { key: "Enter" });
    fireEvent.change(picker, { target: { value: "fr" } });
    fireEvent.keyDown(picker, { key: "Enter" });
    expect(save.getAttribute("aria-disabled")).toBeNull();
    fireEvent.click(save);
    await waitFor(() => expect(api.find("PATCH", "/instances/7")).toHaveLength(1));
    expect(api.find("PATCH", "/instances/7")[0]?.body).toEqual({
      settings: { titles_languages: ["ko", "fr"] },
    });
  });

  it("shows a failed settings save in the save bar and says what blocks Save", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [INST] },
      "PATCH /instances/{id}": {
        status: 400,
        body: apiError(
          "bazarr_not_configured",
          "Connect Bazarr to this instance before choosing it for subtitles.",
        ),
      },
    });
    renderPage(<InstanceDetailPage />, {
      path: "/instances/7?tab=settings",
      route: "/instances/:id",
    });
    fireEvent.click(await screen.findByRole("button", { name: "Show all settings" }));
    const attempts = await screen.findByLabelText("Attempts before giving up");
    fireEvent.change(attempts, { target: { value: "50" } });
    const save = screen.getByRole("button", { name: "Save settings" });
    // The status, buttons and any error share the bar that sticks to the screen's bottom.
    const bar = save.parentElement?.parentElement as HTMLElement;
    expect(within(bar).getByRole("status").textContent).toBe("Fix 1 field before saving");

    fireEvent.change(attempts, { target: { value: "5" } });
    expect(within(bar).getByRole("status").textContent).toBe("1 unsaved change");
    fireEvent.click(save);
    expect((await within(bar).findByRole("alert")).textContent).toContain(
      "Connect Bazarr to this instance before choosing it for subtitles.",
    );
    // The next edit clears it.
    fireEvent.change(attempts, { target: { value: "6" } });
    expect(within(bar).queryByRole("alert")).toBeNull();
  });

  it("keeps the settings bar's height on the form, for its fields to keep clear of", async () => {
    const observed = stubResizeObserver();
    mockApi({ "GET /instances": { status: 200, body: [INST] } });
    renderPage(<InstanceDetailPage />, {
      path: "/instances/7?tab=settings",
      route: "/instances/:id",
    });
    const save = await screen.findByRole("button", { name: "Save settings" });
    const bar = save.parentElement?.parentElement as HTMLElement;
    const form = bar.parentElement as HTMLElement;
    expect(form.tagName).toBe("FORM");
    expect(watching(observed, bar)).toHaveLength(1);
    // Wrapped to two rows on a phone.
    watching(observed, bar)[0]?.report(93.5);
    expect(form.style.getPropertyValue("--save-bar-h")).toBe("93.5px");
  });

  it("keeps the saved confirmation although the save bumps updated_at", async () => {
    let current = INST;
    mockApi({
      "GET /instances": () => ({ status: 200, body: [current] }),
      "PATCH /instances/{id}": () => {
        current = {
          ...INST,
          updated_at: INST.updated_at + 1,
          settings: { ...INST.settings, max_attempts: 5 },
        };
        return { status: 200, body: current };
      },
    });
    renderPage(<InstanceDetailPage />, {
      path: "/instances/7?tab=settings",
      route: "/instances/:id",
    });
    fireEvent.click(await screen.findByRole("button", { name: "Show all settings" }));
    const field = await screen.findByLabelText("Attempts before giving up");
    fireEvent.change(field, { target: { value: "5" } });
    fireEvent.click(screen.getByRole("button", { name: "Save settings" }));
    expect(await screen.findByText("Settings saved.")).toBeTruthy();
    await new Promise((r) => setTimeout(r, 100));
    expect(screen.getByText("Settings saved.")).toBeTruthy();
    expect((screen.getByLabelText("Attempts before giving up") as HTMLInputElement).value).toBe(
      "5",
    );
  });
});

describe("settings spec", () => {
  it("matches the SPEC §5.5 ranges", () => {
    const all = SETTING_GROUPS.flatMap((g) => g.specs);
    const spec = (key: string) => {
      const found = all.find((s) => s.key === key);
      if (!found) throw new Error(key);
      return found;
    };
    expect(rangeError(spec("cycle_interval"), 299)).not.toBeNull();
    expect(rangeError(spec("cycle_interval"), 300)).toBeNull();
    expect(rangeError(spec("exhausted_retry_after"), 0)).toBeNull();
    expect(rangeError(spec("season_pack_threshold"), 0.05)).not.toBeNull();
    expect(rangeError(spec("daily_search_cap"), 10_000)).toBeNull();
    expect(rangeError(spec("daily_upgrade_cap"), 0)).not.toBeNull();
    expect(rangeError(spec("daily_upgrade_cap"), 50)).toBeNull();
    expect(rangeError(spec("queue_daily_actions"), 0)).not.toBeNull();
    expect(rangeError(spec("queue_daily_actions"), 1000)).toBeNull();
    expect(rangeError(spec("queue_actions_per_scan"), 0)).not.toBeNull();
    expect(rangeError(spec("queue_actions_per_scan"), 1000)).toBeNull();
    expect(rangeError(spec("queue_stalled_after"), 3599)).not.toBeNull();
    expect(rangeError(spec("queue_blocked_after"), 30 * 86_400)).toBeNull();
    // 0 turns the warning off; anything else must be 1 h – 30 d, as the server checks.
    expect(rangeError(spec("queue_no_progress_after"), 0)).toBeNull();
    expect(rangeError(spec("queue_no_progress_after"), 3600)).toBeNull();
    expect(rangeError(spec("queue_no_progress_after"), 1800)).toBe("Use 0 or 1 h – 30 days.");
    // The message states the range, not the hint's prose.
    expect(rangeError(spec("daily_upgrade_cap"), 0)).toBe("Use 1 – 10,000.");
    expect(rangeError(spec("bazarr_daily_cap"), 0)).toBe("Use 1 – 1,000.");
    expect(rangeError(spec("cycle_interval"), 299)).toBe("Use 5 min – 1 day.");
    expect(rangeError(spec("exhausted_retry_after"), -1)).toBe("Use 0 – 365 days.");
    expect(rangeError(spec("loop_imports"), 0)).toBeNull();
    expect(rangeError(spec("loop_imports"), 21)).toBe("Use 0 – 20.");
    expect(rangeError(spec("loop_retry_after"), 366 * 86_400)).toBe("Use 0 – 365 days.");
    // 98 fields plus the title languages (the features' master switches have no field of their own).
    expect(all).toHaveLength(99);
    expect(rangeError(spec("cooldown_max"), 86_399)).not.toBeNull();
    expect(rangeError(spec("cooldown_max"), 60 * 86_400)).toBeNull();
    expect(rangeError(spec("titles_languages"), [])).toBe("Pick at least one language.");
    expect(rangeError(spec("titles_languages"), ["fr"])).toBeNull();
    expect(bestUnit(604_800)).toBe("days");
    expect(bestUnit(5400)).toBe("minutes");
  });
});

describe("schedule settings", () => {
  const spec = (key: string) => {
    const found = SETTING_GROUPS.flatMap((g) => g.specs).find((s) => s.key === key);
    if (!found) throw new Error(key);
    return found;
  };

  it("reads and writes clock times and UTC offsets", () => {
    expect(clockText(75)).toBe("01:15");
    expect(parseClock("18:30")).toBe(1110);
    expect(parseClock("24:00")).toBeNaN();
    expect(parseClock("6pm")).toBeNaN();
    expect(offsetText(120)).toBe("UTC+02:00");
    expect(offsetText(-330)).toBe("UTC−05:30");
    expect(parseOffset("+02:00")).toBe(120);
    expect(parseOffset("-5")).toBe(-300);
    expect(parseOffset("UTC−05:30")).toBe(-330);
    expect(parseOffset("noon")).toBeNaN();
  });

  it("mirrors the server ranges", () => {
    expect(rangeError(spec("window_start"), 1440)).not.toBeNull();
    expect(rangeError(spec("window_start"), 0)).toBeNull();
    expect(rangeError(spec("window_days"), 0)).not.toBeNull();
    expect(rangeError(spec("window_days"), 127)).toBeNull();
    expect(rangeError(spec("window_days"), 128)).not.toBeNull();
    expect(rangeError(spec("window_utc_offset"), 841)).not.toBeNull();
    expect(rangeError(spec("window_utc_offset"), -720)).toBeNull();
    expect(rangeError(spec("window_end"), NaN)).toBe("Enter a time like 18:30.");
  });

  it("disables the window's fields while hunting runs at any time", async () => {
    mockApi({ "GET /instances": { status: 200, body: [INST] } });
    renderPage(<InstanceDetailPage />, {
      path: "/instances/7?tab=settings",
      route: "/instances/:id",
    });
    const mode = await screen.findByLabelText("Hunting window");
    expect((mode as HTMLSelectElement).value).toBe("always");
    const fields = () => [
      screen.getByLabelText("Window starts"),
      screen.getByLabelText("Window ends"),
      screen.getByLabelText("Your time zone"),
      screen.getByRole("button", { name: "Use this browser's time zone" }),
      ...within(screen.getByRole("group", { name: "Days" })).getAllByRole("checkbox"),
    ];
    for (const f of fields()) expect(f).toHaveProperty("disabled", true);
    fireEvent.change(mode, { target: { value: "only_within" } });
    for (const f of fields()) expect(f).toHaveProperty("disabled", false);

    // A field in error stays usable at any time, or Save stays blocked; the edit that fixes it
    // must not disable it (and drop focus) mid-typing.
    const end = screen.getByLabelText("Window ends");
    fireEvent.change(end, { target: { value: "18:00" } });
    const days = () => within(screen.getByRole("group", { name: "Days" })).getAllByRole("checkbox");
    for (const day of days()) fireEvent.click(day);
    fireEvent.change(mode, { target: { value: "always" } });
    expect(end).toHaveProperty("disabled", false);
    for (const day of days()) expect(day).toHaveProperty("disabled", false);
    expect(screen.getByLabelText("Window starts")).toHaveProperty("disabled", true);
    end.focus();
    fireEvent.change(end, { target: { value: "23:30" } });
    expect(end).toHaveProperty("disabled", false);
    expect(document.activeElement).toBe(end);
    fireEvent.click(within(screen.getByRole("group", { name: "Days" })).getByLabelText("Mon"));
    for (const day of days()) expect(day).toHaveProperty("disabled", false);
    // Until the mode changes again: then only a field still in error stays usable.
    fireEvent.change(mode, { target: { value: "only_within" } });
    fireEvent.change(mode, { target: { value: "always" } });
    for (const f of fields()) expect(f).toHaveProperty("disabled", true);
    // Or until the edits are discarded.
    fireEvent.change(mode, { target: { value: "only_within" } });
    fireEvent.change(end, { target: { value: "18:00" } });
    fireEvent.change(mode, { target: { value: "always" } });
    fireEvent.change(end, { target: { value: "23:30" } });
    expect(end).toHaveProperty("disabled", false);
    fireEvent.click(screen.getByRole("button", { name: "Discard" }));
    for (const f of fields()) expect(f).toHaveProperty("disabled", true);
  });

  it("saves a quiet-hours window and refuses an empty one", async () => {
    let body: unknown;
    let current = INST;
    mockApi({
      "GET /instances": () => ({ status: 200, body: [current] }),
      "PATCH /instances/{id}": (req) => {
        body = req.body;
        const patch = (req.body as { settings: Record<string, unknown> }).settings;
        current = { ...INST, settings: { ...INST.settings, ...patch } as typeof INST.settings };
        return { status: 200, body: current };
      },
    });
    renderPage(<InstanceDetailPage />, {
      path: "/instances/7?tab=settings",
      route: "/instances/:id",
    });
    fireEvent.change(await screen.findByLabelText("Hunting window"), {
      target: { value: "never_within" },
    });
    fireEvent.change(screen.getByLabelText("Window starts"), { target: { value: "19:00" } });
    fireEvent.click(within(screen.getByRole("group", { name: "Days" })).getByLabelText("Sun"));
    // Without a time zone the fixed offset counts; with one it is out of play.
    fireEvent.change(screen.getByLabelText("Fixed UTC offset"), { target: { value: "+02:00" } });
    const zone = screen.getByLabelText("Your time zone") as HTMLInputElement;
    expect(zone.value).toBe("Fixed UTC offset");
    fireEvent.change(zone, { target: { value: "new y" } });
    fireEvent.mouseDown(screen.getByRole("option", { name: "America/New York" }));
    expect(zone.value).toBe("America/New York");
    expect(screen.getByLabelText("Fixed UTC offset")).toHaveProperty("disabled", true);
    fireEvent.click(screen.getByRole("button", { name: "Save settings" }));
    await waitFor(() => expect(body).toBeTruthy());
    expect(body).toEqual({
      settings: {
        window_mode: "never_within",
        window_start: 1140,
        window_days: 63,
        window_time_zone: "America/New_York",
        window_utc_offset: 120,
      },
    });

    const days = screen.getByRole("group", { name: "Days" });
    expect(description(days)).toContain("The day the window starts on");
    for (const day of within(days).getAllByRole("checkbox")) {
      if ((day as HTMLInputElement).checked) fireEvent.click(day);
    }
    expect(description(screen.getByRole("group", { name: "Days" }))).toContain(
      "Pick at least one day.",
    );

    fireEvent.change(screen.getByLabelText("Window ends"), { target: { value: "19:00" } });
    expect(
      await screen.findByText("The window must start and end at different times."),
    ).toBeTruthy();
    expect(
      screen.getByRole("button", { name: "Save settings" }).getAttribute("aria-disabled"),
    ).toBe("true");
  });
});

describe("Bazarr connection", () => {
  const withBazarr = (over: object = {}) =>
    instance({
      id: 7,
      name: "Movies",
      bazarr: {
        configured: true,
        base_url: "https://bazarr.example.com/",
        allow_http: false,
        api_key_set: true,
        version: "1.6.2",
        last_ok_at: Math.floor(Date.now() / 1000) - 60,
        ...over,
      },
    });
  const page = (path = "/instances/7") =>
    renderPage(<InstanceDetailPage />, { path, route: "/instances/:id" });

  it("offers the extra files fix on a Radarr instance's card, with what is wrong", async () => {
    const current = { import_extra_files: false, extra_file_extensions: "nfo" };
    mockApi({
      "GET /instances": { status: 200, body: [withBazarr()] },
      "GET /instances/{id}/extra-files": {
        status: 200,
        body: {
          applies: true,
          ok: false,
          current,
          proposed: { import_extra_files: true, extra_file_extensions: "nfo,srt" },
          changed_at: null,
          left: [],
        },
      },
    });
    page();
    expect(await screen.findByRole("button", { name: "Fix this in Radarr" })).toBeTruthy();
    expect(screen.getByText(/External subtitles are invisible/)).toBeTruthy();
  });

  it("says nothing about extra files when Radarr needs no fix or cannot answer", async () => {
    for (const answer of [
      {
        status: 200,
        body: {
          applies: true,
          ok: true,
          current: { import_extra_files: true, extra_file_extensions: "srt" },
          proposed: null,
          changed_at: null,
          left: [],
        },
      },
      { status: 502, body: apiError("instance_unreachable") },
    ]) {
      const api = mockApi({
        "GET /instances": { status: 200, body: [withBazarr()] },
        "GET /instances/{id}/extra-files": answer,
      });
      const { unmount } = page();
      await screen.findByText("Used for subtitles");
      await waitFor(() => expect(api.find("GET", "/instances/7/extra-files")).toHaveLength(1));
      expect(screen.queryByText(/External subtitles are invisible/)).toBeNull();
      expect(screen.queryByRole("button", { name: "Fix this in Radarr" })).toBeNull();
      const card = screen.getByRole("heading", { name: "Bazarr" }).parentElement as HTMLElement;
      expect(within(card).queryByRole("alert")).toBeNull();
      unmount();
    }
  });

  it("offers to connect Bazarr, tests and saves with a write-only key", async () => {
    const api = mockApi({
      "GET /instances": { status: 200, body: [INST] },
      "POST /instances/{id}/bazarr/test": { status: 200, body: { ok: true, version: "1.6.2" } },
      "PUT /instances/{id}/bazarr": {
        status: 200,
        body: { configured: true, allow_http: false, api_key_set: true },
      },
    });
    page();
    fireEvent.click(await screen.findByRole("button", { name: "Connect Bazarr" }));
    const dialog = await screen.findByRole("dialog", { name: "Connect Bazarr" });
    expect(within(dialog).getByLabelText<HTMLInputElement>("Bazarr API key").type).toBe("password");

    // Nothing is sent while the form is incomplete.
    fireEvent.click(within(dialog).getByRole("button", { name: "Save connection" }));
    expect(await within(dialog).findByText(/Enter a URL starting with https/)).toBeTruthy();
    expect(api.find("PUT", "/instances/7/bazarr")).toHaveLength(0);

    fireEvent.change(within(dialog).getByLabelText("Bazarr URL"), {
      target: { value: "http://bazarr:6767" },
    });
    expect(await within(dialog).findByText(/Plain HTTP needs/)).toBeTruthy();
    const regions = [...dialog.querySelectorAll("[aria-live]")];
    const http = within(dialog).getByLabelText("Allow plain HTTP");
    fireEvent.click(http);
    expect(regions).toContain(
      within(dialog)
        .getByText(/sends the API key unencrypted/)
        .closest("[aria-live]"),
    );
    expect(description(http)).toContain("sends the API key unencrypted");
    fireEvent.change(within(dialog).getByLabelText("Bazarr API key"), {
      target: { value: "0123456789abcdef" },
    });
    fireEvent.click(within(dialog).getByRole("button", { name: "Test connection" }));
    expect(await within(dialog).findByText(/Connected · Bazarr 1\.6\.2/)).toBeTruthy();
    expect(api.find("POST", "/instances/7/bazarr/test")[0]?.body).toEqual({
      base_url: "http://bazarr:6767",
      allow_http: true,
      api_key: "0123456789abcdef",
    });

    fireEvent.click(within(dialog).getByRole("button", { name: "Save connection" }));
    await waitFor(() => expect(api.find("PUT", "/instances/7/bazarr")).toHaveLength(1));
    expect(api.find("PUT", "/instances/7/bazarr")[0]?.body).toEqual({
      base_url: "http://bazarr:6767",
      allow_http: true,
      api_key: "0123456789abcdef",
    });
  });

  it("says why it cannot test Bazarr yet instead of greying the button out", async () => {
    const api = mockApi({ "GET /instances": { status: 200, body: [INST] } });
    page();
    fireEvent.click(await screen.findByRole("button", { name: "Connect Bazarr" }));
    const dialog = await screen.findByRole("dialog", { name: "Connect Bazarr" });
    const testButton = within(dialog).getByRole<HTMLButtonElement>("button", {
      name: "Test connection",
    });
    expect(testButton.disabled).toBe(false);
    fireEvent.click(testButton);
    expect(within(dialog).getByText(/Enter a URL starting with https/)).toBeTruthy();
    expect(
      within(dialog).getByText("Enter the API key from Bazarr's Settings → General."),
    ).toBeTruthy();
    expect(api.find("POST", "/instances/7/bazarr/test")).toHaveLength(0);
  });

  it("keeps a typed Bazarr URL through a click beside the dialog", async () => {
    mockApi({ "GET /instances": { status: 200, body: [INST] } });
    page();
    fireEvent.click(await screen.findByRole("button", { name: "Connect Bazarr" }));
    let dialog = await screen.findByRole("dialog", { name: "Connect Bazarr" });
    expect(document.activeElement).toBe(within(dialog).getByLabelText("Bazarr URL"));
    // Untouched, it closes like any dialog.
    pressBackdrop(dialog);
    expect(screen.queryByRole("dialog")).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "Connect Bazarr" }));
    dialog = await screen.findByRole("dialog", { name: "Connect Bazarr" });
    fireEvent.change(within(dialog).getByLabelText("Bazarr URL"), {
      target: { value: "https://bazarr.example.com" },
    });
    pressBackdrop(dialog);
    expect(screen.getByRole("dialog")).toBe(dialog);
    fireEvent.click(within(dialog).getByRole("button", { name: "Close" }));
    answerDiscard("Keep editing");
    expect(screen.getByRole("dialog")).toBe(dialog);
  });

  it("shows a stored connection, never its key, and can test and remove it", async () => {
    const api = mockApi({
      "GET /instances": { status: 200, body: [withBazarr()] },
      "POST /instances/{id}/bazarr/test": { status: 200, body: { ok: true, version: "1.6.2" } },
      "DELETE /instances/{id}/bazarr": { status: 204 },
    });
    page();
    expect(await screen.findByText("https://bazarr.example.com/")).toBeTruthy();
    // The *arr key and Bazarr's: both write-only.
    expect(screen.getAllByText("Stored (never shown)", { selector: "dd" })).toHaveLength(2);
    expect(screen.getByText("1.6.2")).toBeTruthy();
    expect(screen.getByText(/Working/)).toBeTruthy();

    // The *arr has a "Test connection" of its own; this is the one in the Bazarr card.
    const card = screen.getByRole("heading", { name: "Bazarr" }).parentElement as HTMLElement;
    fireEvent.click(within(card).getByRole("button", { name: "Test connection" }));
    await waitFor(() => expect(api.find("POST", "/instances/7/bazarr/test")).toHaveLength(1));
    // The stored key tests the stored URL: no key in the body.
    expect(api.find("POST", "/instances/7/bazarr/test")[0]?.body).toEqual({
      base_url: "https://bazarr.example.com/",
      allow_http: false,
    });

    fireEvent.click(screen.getByRole("button", { name: "Remove" }));
    fireEvent.click(await screen.findByRole("button", { name: "Remove connection" }));
    await waitFor(() => expect(api.find("DELETE", "/instances/7/bazarr")).toHaveLength(1));
  });

  it("gives the exact time of Bazarr's last answer", async () => {
    const stored = withBazarr();
    mockApi({ "GET /instances": { status: 200, body: [stored] } });
    page();
    const working = await screen.findByText(/Working/);
    expect(working.querySelector("time")?.title).toBe(
      formatDateTime(stored.bazarr.last_ok_at ?? 0),
    );
  });

  it("asks for the key again when the URL changes and shows the last error", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [withBazarr({ last_error: "bazarr_auth_failed" })] },
    });
    page();
    const chip = await screen.findByText("Bazarr rejected the API key.");
    // A long error wraps inside a phone's width instead of running off the screen.
    expect(chip.classList.contains(ui.chipWrap as string)).toBe(true);
    fireEvent.click(screen.getByRole("button", { name: "Edit" }));
    const dialog = await screen.findByRole("dialog", { name: "Edit the Bazarr connection" });
    expect(within(dialog).getByLabelText<HTMLInputElement>("Bazarr API key").value).toBe("");
    fireEvent.change(within(dialog).getByLabelText("Bazarr URL"), {
      target: { value: "https://other.example.com" },
    });
    fireEvent.click(within(dialog).getByRole("button", { name: "Save connection" }));
    expect(
      await within(dialog).findByText("Changing the URL needs the API key again."),
    ).toBeTruthy();
  });

  it("keeps settings changed elsewhere while another field has unsaved edits", async () => {
    let removed = false;
    const connected = withBazarr({ last_ok_at: null });
    const before = { ...connected, settings: { ...connected.settings, subtitle_fix: "bazarr" } };
    // Removing Bazarr makes the server report subtitle-only findings again; here a full sync
    // interval changed elsewhere meanwhile, too.
    const after = {
      ...INST,
      settings: { ...INST.settings, subtitle_fix: "report", full_sync_interval: 172_800 },
    };
    const api = mockApi({
      "GET /instances": () => ({ status: 200, body: [removed ? after : before] }),
      "DELETE /instances/{id}/bazarr": () => {
        removed = true;
        return { status: 204 };
      },
      "PATCH /instances/{id}": { status: 200, body: after },
    });
    page("/instances/7?tab=settings");
    fireEvent.change(await screen.findByLabelText("Searches per hour"), {
      target: { value: "33" },
    });
    fireEvent.click(screen.getByRole("tab", { name: "Overview" }));
    fireEvent.click(await screen.findByRole("button", { name: "Remove" }));
    fireEvent.click(await screen.findByRole("button", { name: "Remove connection" }));
    await screen.findByRole("button", { name: "Connect Bazarr" });
    fireEvent.click(screen.getByRole("tab", { name: "Settings" }));

    expect(screen.getByText("1 unsaved change")).toBeTruthy();
    expect(screen.getByLabelText<HTMLSelectElement>("Subtitle-only findings").value).toBe("report");
    expect(screen.getByLabelText<HTMLInputElement>("Full sync every").value).toBe("2");
    expect(screen.getByLabelText<HTMLInputElement>("Searches per hour").value).toBe("33");
    fireEvent.click(screen.getByRole("button", { name: "Save settings" }));
    await waitFor(() => expect(api.find("PATCH", "/instances/7")).toHaveLength(1));
    expect(api.find("PATCH", "/instances/7")[0]?.body).toEqual({
      settings: { hourly_search_cap: 33 },
    });
  });

  it("shows the server's api_key_required on the key field", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [withBazarr()] },
      "PUT /instances/{id}/bazarr": {
        status: 400,
        body: apiError("api_key_required", "Enter Bazarr's API key."),
      },
    });
    page();
    fireEvent.click(await screen.findByRole("button", { name: "Edit" }));
    const dialog = await screen.findByRole("dialog", { name: "Edit the Bazarr connection" });
    fireEvent.click(within(dialog).getByLabelText("Allow plain HTTP"));
    fireEvent.click(within(dialog).getByRole("button", { name: "Save connection" }));
    expect(await within(dialog).findByText("Enter Bazarr's API key.")).toBeTruthy();
    const key = within(dialog).getByLabelText("Bazarr API key");
    expect(key.getAttribute("aria-invalid")).toBe("true");
    fireEvent.change(key, { target: { value: "0123456789abcdef" } });
    expect(within(dialog).queryByText("Enter Bazarr's API key.")).toBeNull();
  });

  it("takes focus to the key field whenever the server asks for the key", async () => {
    const api = mockApi({
      "GET /instances": { status: 200, body: [withBazarr()] },
      "PUT /instances/{id}/bazarr": {
        status: 400,
        body: apiError("api_key_required", "Enter Bazarr's API key."),
      },
    });
    page();
    fireEvent.click(await screen.findByRole("button", { name: "Edit" }));
    const dialog = await screen.findByRole("dialog", { name: "Edit the Bazarr connection" });
    const key = within(dialog).getByLabelText("Bazarr API key");
    const http = within(dialog).getByLabelText("Allow plain HTTP");
    const save = within(dialog).getByRole("button", { name: "Save connection" });
    fireEvent.click(http);
    save.focus();
    fireEvent.click(save);
    await waitFor(() => expect(document.activeElement).toBe(key));
    expect(description(key)).toContain("Enter Bazarr's API key.");
    // Only the plain-HTTP choice changes before the next try: the same 400 must still be heard.
    http.focus();
    fireEvent.click(http);
    save.focus();
    fireEvent.click(save);
    await waitFor(() => expect(api.find("PUT", "/instances/7/bazarr")).toHaveLength(2));
    await waitFor(() => expect(document.activeElement).toBe(key));
    expect(description(key)).toContain("Enter Bazarr's API key.");
  });

  it("lets Bazarr be chosen for subtitles only once it is connected", async () => {
    mockApi({ "GET /instances": { status: 200, body: [INST] } });
    page("/instances/7?tab=settings");
    const choice = await screen.findByLabelText("Subtitle-only findings");
    const option = within(choice).getByRole("option", { name: /Bazarr/ }) as HTMLOptionElement;
    expect(option.disabled).toBe(true);
    expect(option.textContent).toContain("connect Bazarr first");
  });

  it("enables the choice once connected", async () => {
    mockApi({ "GET /instances": { status: 200, body: [withBazarr()] } });
    page("/instances/7?tab=settings");
    const choice = await screen.findByLabelText("Subtitle-only findings");
    const option = within(choice).getByRole("option", { name: /Bazarr/ }) as HTMLOptionElement;
    expect(option.disabled).toBe(false);
  });
});

describe("assignments", () => {
  it("sets a target per series type on a Sonarr instance and limits a tag rule to one", async () => {
    const sonarr = instance({ id: 7, name: "Shows", kind: "sonarr" });
    const api = mockApi({
      "GET /instances": { status: 200, body: [sonarr] },
      "GET /instances/{id}/assignments": {
        status: 200,
        body: { default_target_id: 1, type_defaults: [], overrides: [] },
      },
      "GET /instances/{id}/tags": { status: 200, body: [{ id: 4, label: "kids" }] },
      "GET /targets": {
        status: 200,
        body: [
          { id: 1, name: "German household", definition: {}, used_by: [7] },
          { id: 2, name: "Japanese original", definition: {}, used_by: [] },
        ],
      },
      "PUT /instances/{id}/assignments": (req) => ({ status: 200, body: req.body }),
    });
    renderPage(<InstanceDetailPage />, {
      path: "/instances/7?tab=assignments",
      route: "/instances/:id",
    });
    const anime = await screen.findByLabelText<HTMLSelectElement>("Anime");
    expect(anime.value).toBe("same");
    expect(screen.getByLabelText<HTMLSelectElement>("Daily").value).toBe("same");
    fireEvent.change(anime, { target: { value: "2" } });
    fireEvent.change(screen.getByLabelText("Daily"), { target: { value: "exclude" } });
    fireEvent.click(screen.getByRole("button", { name: "Add tag rule" }));
    const typeSelect = screen.getByLabelText("Series type for rule 1");
    fireEvent.change(typeSelect, { target: { value: "anime" } });
    // The same element: a new row would have dropped the keyboard's focus.
    expect(screen.getByLabelText("Series type for rule 1")).toBe(typeSelect);
    fireEvent.click(screen.getByRole("button", { name: "Save assignments" }));
    await screen.findByText("Assignments saved. Findings are re-evaluated.");
    const [put] = api.find("PUT", "/instances/7/assignments");
    expect(put?.body).toEqual({
      default_target_id: 1,
      type_defaults: [
        { series_type: "anime", target_id: 2 },
        { series_type: "daily", target_id: null },
      ],
      overrides: [{ tag_id: 4, series_type: "anime", target_id: 1 }],
    });
    // Back to the default target drops the type's own entry.
    fireEvent.change(screen.getByLabelText("Anime"), { target: { value: "same" } });
    fireEvent.click(screen.getByRole("button", { name: "Save assignments" }));
    await screen.findByText("Assignments saved. Findings are re-evaluated.");
    expect(api.find("PUT", "/instances/7/assignments")[1]?.body).toMatchObject({
      type_defaults: [{ series_type: "daily", target_id: null }],
    });
  });

  it("is not dirty again once an edit is put back, whatever its place in the list", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [instance({ id: 7, name: "Shows", kind: "sonarr" })] },
      "GET /instances/{id}/assignments": {
        status: 200,
        body: {
          default_target_id: 1,
          type_defaults: [
            { series_type: "standard", target_id: 1 },
            { series_type: "anime", target_id: 2 },
          ],
          overrides: [],
        },
      },
      "GET /instances/{id}/tags": { status: 200, body: [] },
      "GET /targets": {
        status: 200,
        body: [
          { id: 1, name: "German household", definition: {}, used_by: [7] },
          { id: 2, name: "Japanese original", definition: {}, used_by: [] },
        ],
      },
    });
    renderPage(<InstanceDetailPage />, {
      path: "/instances/7?tab=assignments",
      route: "/instances/:id",
    });
    const standard = await screen.findByLabelText("Standard");
    const save = screen.getByRole("button", { name: "Save assignments" });
    expect(save.getAttribute("aria-disabled")).toBe("true");
    fireEvent.change(standard, { target: { value: "same" } });
    expect(save.getAttribute("aria-disabled")).toBeNull();
    fireEvent.change(standard, { target: { value: "1" } });
    expect(save.getAttribute("aria-disabled")).toBe("true");
  });

  it("offers no series types on a Radarr instance", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [INST] },
      "GET /instances/{id}/assignments": {
        status: 200,
        body: { default_target_id: null, type_defaults: [], overrides: [] },
      },
      "GET /instances/{id}/tags": { status: 200, body: [{ id: 4, label: "kids" }] },
      "GET /targets": { status: 200, body: [] },
    });
    renderPage(<InstanceDetailPage />, {
      path: "/instances/7?tab=assignments",
      route: "/instances/:id",
    });
    await screen.findByLabelText("Default target");
    expect(screen.queryByLabelText("Anime")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Add tag rule" }));
    expect(screen.queryByLabelText("Series type for rule 1")).toBeNull();
  });

  it("shows a failed save in the save bar", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [INST] },
      "GET /instances/{id}/assignments": {
        status: 200,
        body: { default_target_id: null, type_defaults: [], overrides: [] },
      },
      "GET /instances/{id}/tags": { status: 200, body: [] },
      "GET /targets": {
        status: 200,
        body: [{ id: 1, name: "German household", definition: {}, used_by: 0 }],
      },
      "PUT /instances/{id}/assignments": {
        status: 400,
        body: apiError("unknown_target", "That target no longer exists."),
      },
    });
    renderPage(<InstanceDetailPage />, {
      path: "/instances/7?tab=assignments",
      route: "/instances/:id",
    });
    fireEvent.change(await screen.findByLabelText("Default target"), { target: { value: "1" } });
    const save = screen.getByRole("button", { name: "Save assignments" });
    fireEvent.click(save);
    const bar = save.parentElement?.parentElement as HTMLElement;
    expect((await within(bar).findByRole("alert")).textContent).toContain(
      "That target no longer exists.",
    );
  });

  it("keeps the save bar's height on the editor, for its rules to keep clear of", async () => {
    const observed = stubResizeObserver();
    mockApi({
      "GET /instances": { status: 200, body: [INST] },
      "GET /instances/{id}/assignments": {
        status: 200,
        body: { default_target_id: null, type_defaults: [], overrides: [] },
      },
      "GET /instances/{id}/tags": { status: 200, body: [] },
      "GET /targets": { status: 200, body: [] },
    });
    renderPage(<InstanceDetailPage />, {
      path: "/instances/7?tab=assignments",
      route: "/instances/:id",
    });
    const save = await screen.findByRole("button", { name: "Save assignments" });
    const bar = save.parentElement?.parentElement as HTMLElement;
    const editor = bar.parentElement as HTMLElement;
    expect(within(editor).getByLabelText("Default target")).toBeTruthy();
    expect(watching(observed, bar)).toHaveLength(1);
    // Grown with a failed save's message.
    watching(observed, bar)[0]?.report(113);
    expect(editor.style.getPropertyValue("--save-bar-h")).toBe("113px");
  });

  it("keeps the editor when a refresh after saving fails", async () => {
    let lists = 0;
    mockApi({
      "GET /instances": { status: 200, body: [INST] },
      "GET /instances/{id}/assignments": {
        status: 200,
        body: { default_target_id: null, type_defaults: [], overrides: [] },
      },
      "GET /instances/{id}/tags": { status: 200, body: [] },
      // Saving refreshes the targets (their usage changed); that refresh fails.
      "GET /targets": () =>
        ++lists === 1
          ? {
              status: 200,
              body: [{ id: 1, name: "German household", definition: {}, used_by: [] }],
            }
          : { status: 502, body: apiError("internal") },
      "PUT /instances/{id}/assignments": {
        status: 200,
        body: { default_target_id: 1, type_defaults: [], overrides: [] },
      },
    });
    renderPage(<InstanceDetailPage />, {
      path: "/instances/7?tab=assignments",
      route: "/instances/:id",
    });
    fireEvent.change(await screen.findByLabelText("Default target"), { target: { value: "1" } });
    fireEvent.click(screen.getByRole("button", { name: "Save assignments" }));
    await waitFor(() => expect(lists).toBe(2));
    await new Promise((r) => setTimeout(r, 50));
    expect(screen.getByText("Assignments saved. Findings are re-evaluated.")).toBeTruthy();
    expect(screen.getByLabelText<HTMLSelectElement>("Default target").value).toBe("1");
    expect(screen.queryByText("Could not load this")).toBeNull();
  });

  it("keeps focus on the tag rules while moving and removing them", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [INST] },
      "GET /instances/{id}/assignments": {
        status: 200,
        body: {
          default_target_id: null,
          type_defaults: [],
          overrides: [
            { tag_id: 1, target_id: null },
            { tag_id: 2, target_id: null },
          ],
        },
      },
      "GET /instances/{id}/tags": {
        status: 200,
        body: [
          { id: 1, label: "anime" },
          { id: 2, label: "kids" },
          { id: 3, label: "4k" },
        ],
      },
      "GET /targets": { status: 200, body: [] },
    });
    renderPage(<InstanceDetailPage />, {
      path: "/instances/7?tab=assignments",
      route: "/instances/:id",
    });
    // Moved to the bottom, its "down" is disabled: focus goes to its "up".
    fireEvent.click(await screen.findByRole("button", { name: "Move anime down" }));
    await waitFor(() =>
      expect(document.activeElement).toBe(screen.getByRole("button", { name: "Move anime up" })),
    );
    expect(screen.getByLabelText("Tag for rule 2")).toHaveProperty("value", "1");
    // Removing the first rule hands focus to the next rule's ✕, the last one to adding a rule.
    fireEvent.click(screen.getByRole("button", { name: "Remove rule for kids" }));
    await waitFor(() =>
      expect(document.activeElement).toBe(
        screen.getByRole("button", { name: "Remove rule for anime" }),
      ),
    );
    fireEvent.click(screen.getByRole("button", { name: "Remove rule for anime" }));
    await waitFor(() =>
      expect(document.activeElement).toBe(screen.getByRole("button", { name: "Add tag rule" })),
    );
  });

  it("says tags load with the first sync only until the instance has synced", async () => {
    for (const [at, said] of [
      [null, "The instance has no tags (they load with the first sync)."],
      [1_700_000_000, "Movies had no tags at its last sync. Add one there, then sync again."],
    ] as const) {
      const last_sync = { at, ok: at ? true : null, error: null, report: null };
      mockApi({
        "GET /instances": { status: 200, body: [{ ...INST, last_sync }] },
        "GET /instances/{id}/assignments": {
          status: 200,
          body: { default_target_id: null, type_defaults: [], overrides: [] },
        },
        "GET /instances/{id}/tags": { status: 200, body: [] },
        "GET /targets": { status: 200, body: [] },
      });
      const view = renderPage(<InstanceDetailPage />, {
        path: "/instances/7?tab=assignments",
        route: "/instances/:id",
      });
      expect(await screen.findByText(said)).toBeTruthy();
      expect(screen.getByRole<HTMLButtonElement>("button", { name: "Add tag rule" }).disabled).toBe(
        true,
      );
      view.unmount();
    }
  });

  it("reloads the tags once the instance has synced again", async () => {
    let synced = false;
    const api = mockApi({
      "GET /instances": () => ({
        status: 200,
        body: [
          {
            ...INST,
            last_sync: synced
              ? { at: 1_700_000_000, ok: true, error: null, report: null }
              : { at: null, ok: null, error: null, report: null },
          },
        ],
      }),
      "GET /instances/{id}/assignments": {
        status: 200,
        body: { default_target_id: null, type_defaults: [], overrides: [] },
      },
      // The sync stores the *arr's tags before it sets its time.
      "GET /instances/{id}/tags": () => ({
        status: 200,
        body: synced ? [{ id: 3, label: "anime" }] : [],
      }),
      "GET /targets": { status: 200, body: [] },
      "POST /instances/{id}/sync": () => {
        synced = true;
        return { status: 202 };
      },
    });
    renderPage(<InstanceDetailPage />, {
      path: "/instances/7?tab=assignments",
      route: "/instances/:id",
    });
    expect(
      await screen.findByText("The instance has no tags (they load with the first sync)."),
    ).toBeTruthy();
    expect(api.find("GET", "/instances/7/tags")).toHaveLength(1);

    // The Assignments tab stays mounted while the instance syncs from the Overview.
    fireEvent.click(screen.getByRole("tab", { name: "Overview" }));
    fireEvent.click(await screen.findByRole("button", { name: /Sync now/ }));
    await waitFor(() => expect(api.find("GET", "/instances/7/tags")).toHaveLength(2));

    fireEvent.click(screen.getByRole("tab", { name: "Assignments" }));
    const add = await screen.findByRole<HTMLButtonElement>("button", { name: "Add tag rule" });
    await waitFor(() => expect(add.disabled).toBe(false));
    expect(screen.queryByText(/had no tags at its last sync|has no tags/)).toBeNull();
  });

  it("says what a sync found only once the tags have loaded after it", async () => {
    for (const reload of ["held", "failed"] as const) {
      let synced = false;
      let broken = true;
      const api = mockApi({
        "GET /instances": () => ({
          status: 200,
          body: [
            {
              ...INST,
              last_sync: synced
                ? { at: 1_700_000_000, ok: true, error: null, report: null }
                : { at: null, ok: null, error: null, report: null },
            },
          ],
        }),
        "GET /instances/{id}/assignments": {
          status: 200,
          body: { default_target_id: null, type_defaults: [], overrides: [] },
        },
        "GET /instances/{id}/tags": () =>
          synced && broken
            ? { status: 500, body: apiError("internal", "The tags could not be read.") }
            : { status: 200, body: [] },
        "GET /targets": { status: 200, body: [] },
        "POST /instances/{id}/sync": () => {
          synced = true;
          return { status: 202 };
        },
      });
      const view = renderPage(<InstanceDetailPage />, {
        path: "/instances/7?tab=assignments",
        route: "/instances/:id",
      });
      expect(
        await screen.findByText("The instance has no tags (they load with the first sync)."),
      ).toBeTruthy();
      const held = reload === "held" ? hold(api, /\/instances\/7\/tags$/) : [];

      fireEvent.click(screen.getByRole("tab", { name: "Overview" }));
      fireEvent.click(await screen.findByRole("button", { name: /Sync now/ }));
      // The tab knows of the sync and has asked for its tags again.
      if (reload === "held") await waitFor(() => expect(held).toHaveLength(1));
      else await waitFor(() => expect(api.find("GET", "/instances/7/tags")).toHaveLength(2));
      fireEvent.click(screen.getByRole("tab", { name: "Assignments" }));

      // The tags on screen are from before the sync: nothing is said of what it found.
      expect(screen.queryByText(/had no tags at its last sync/)).toBeNull();
      if (reload === "held") {
        expect(screen.getByText("Loading the tags of the last sync…")).toBeTruthy();
      } else {
        const title = await screen.findByText("Could not reload the tags");
        expect(title.closest('[role="alert"]')?.textContent).toContain(
          "The tags could not be read.",
        );
        expect(screen.queryByText(/had no tags at its last sync/)).toBeNull();
      }
      expect(screen.queryByText(/they load with the first sync/)).toBeNull();

      if (reload === "failed") {
        // Loaded after the sync, the tags are what it found.
        broken = false;
        fireEvent.click(screen.getByRole("button", { name: "Retry" }));
        expect(
          await screen.findByText(
            "Movies had no tags at its last sync. Add one there, then sync again.",
          ),
        ).toBeTruthy();
        expect(screen.queryByText("Could not reload the tags")).toBeNull();
      }
      view.unmount();
    }
  });

  it("reloads tags cached from before a sync when the tab comes back", async () => {
    let synced = false;
    const api = mockApi({
      "GET /instances": () => ({
        status: 200,
        body: [
          {
            ...INST,
            last_sync: synced
              ? { at: 1_700_000_000, ok: true, error: null, report: null }
              : { at: null, ok: null, error: null, report: null },
          },
        ],
      }),
      "GET /instances/{id}/assignments": {
        status: 200,
        body: { default_target_id: null, type_defaults: [], overrides: [] },
      },
      "GET /instances/{id}/tags": () => ({
        status: 200,
        body: synced ? [{ id: 3, label: "anime" }] : [],
      }),
      "GET /targets": { status: 200, body: [] },
    });
    // The app's own staleTime: what loaded seconds ago is fresh, so coming back reloads nothing.
    const qc = makeQueryClient();
    qc.setDefaultOptions({ queries: { ...qc.getDefaultOptions().queries, gcTime: Infinity } });
    render(
      <QueryClientProvider client={qc}>
        <MemoryRouter initialEntries={["/instances/7?tab=assignments"]}>
          <Link to="/elsewhere">Elsewhere</Link>
          <Link to="/instances/7?tab=assignments">Back to Movies</Link>
          <Routes>
            <Route path="/instances/:id" element={<InstanceDetailPage />} />
            <Route path="/elsewhere" element={<p>Another page</p>} />
          </Routes>
        </MemoryRouter>
      </QueryClientProvider>,
    );
    expect(
      await screen.findByText("The instance has no tags (they load with the first sync)."),
    ).toBeTruthy();
    fireEvent.click(screen.getByRole("link", { name: "Elsewhere" }));
    await screen.findByText("Another page");

    // Meanwhile the instance syncs and the list learns of it; the tags stay cached, and fresh.
    synced = true;
    await qc.refetchQueries({ queryKey: keys.instances });
    fireEvent.click(screen.getByRole("link", { name: "Back to Movies" }));
    const add = await screen.findByRole<HTMLButtonElement>("button", { name: "Add tag rule" });
    await waitFor(() => expect(add.disabled).toBe(false));
    expect(api.find("GET", "/instances/7/tags")).toHaveLength(2);
    expect(screen.queryByText(/had no tags at its last sync|has no tags/)).toBeNull();
  });

  it("keeps the saved note after the save refreshes the assignments", async () => {
    const target = { id: 1, name: "German household" };
    const api = mockApi({
      "GET /instances": { status: 200, body: [INST] },
      "GET /instances/{id}/assignments": {
        status: 200,
        body: { default_target_id: null, type_defaults: [], overrides: [] },
      },
      "GET /instances/{id}/tags": { status: 200, body: [] },
      "GET /targets": { status: 200, body: [{ ...target, definition: {}, used_by: 0 }] },
      "PUT /instances/{id}/assignments": {
        status: 200,
        body: { default_target_id: 1, type_defaults: [], overrides: [] },
      },
    });
    renderPage(<InstanceDetailPage />, {
      path: "/instances/7?tab=assignments",
      route: "/instances/:id",
    });
    const choice = await screen.findByLabelText("Default target");
    expect(description(choice)).toContain("Applies to items that no tag rule below matches.");
    fireEvent.change(choice, { target: { value: "1" } });
    expect(screen.getByText("Unsaved changes").parentElement?.hasAttribute("data-idle")).toBe(
      false,
    );
    fireEvent.click(screen.getByRole("button", { name: "Save assignments" }));
    await waitFor(() => expect(api.find("PUT", "/instances/7/assignments")).toHaveLength(1));
    expect(await screen.findByText("Assignments saved. Findings are re-evaluated.")).toBeTruthy();
    await new Promise((r) => setTimeout(r, 50));
    expect(screen.getByText("Assignments saved. Findings are re-evaluated.")).toBeTruthy();
    expect((screen.getByLabelText("Default target") as HTMLSelectElement).value).toBe("1");
  });
});

describe("Webhook card", () => {
  it("looks again often while the setup is pending, then rarely, then not at all", () => {
    expect(webhookPollMs("pending", 1)).toBe(1_500);
    expect(webhookPollMs("pending", 40)).toBe(15_000);
    expect(webhookPollMs("synced", 1)).toBe(false);
    expect(webhookPollMs(undefined, 0)).toBe(false);
  });

  const off = {
    level: "off",
    address: null,
    hook_url: null,
    secret_set: false,
    rotated_at: null,
    entry: { state: "off", arr_id: null, last_synced_at: null, last_error: null },
    last_event_at: null,
    last_event_type: null,
    last_test_at: null,
    events_received: 0,
    events_ignored: 0,
  };
  const page = () =>
    renderPage(<InstanceDetailPage />, { path: "/instances/7", route: "/instances/:id" });

  it("needs the address, then switches on with it", async () => {
    let current: object = off;
    const on = {
      ...off,
      level: "on",
      address: "http://predatarr:9797",
      hook_url: "http://predatarr:9797/hooks/7",
      entry: { ...off.entry, state: "synced", arr_id: 3 },
    };
    const api = mockApi({
      "GET /instances": { status: 200, body: [INST] },
      "GET /instances/{id}/webhook": () => ({ status: 200, body: current }),
      "GET /instances/{id}/webhook/preview": {
        status: 200,
        body: { action: "none", changes: [], unmanaged: [], blocked: "address_required" },
      },
      "PUT /instances/{id}/webhook": () => {
        current = on;
        return { status: 200, body: on };
      },
    });
    page();
    const card = await screen.findByRole("region", { name: "Webhook" });
    const toggle = await within(card).findByRole("checkbox", { name: "Webhook on" });
    expect((toggle as HTMLInputElement).disabled).toBe(true);
    expect(
      await within(card).findByText(/Set the address the \*arr reaches predatarr at first/),
    ).toBeTruthy();
    fireEvent.change(within(card).getByLabelText("Address the *arr reaches predatarr at"), {
      target: { value: "http://predatarr:9797" },
    });
    fireEvent.click(within(card).getByRole("checkbox", { name: "Webhook on" }));
    await waitFor(() => expect(api.find("PUT", "/instances/7/webhook")).toHaveLength(1));
    expect(api.find("PUT", "/instances/7/webhook")[0]?.body).toEqual({
      level: "on",
      address: "http://predatarr:9797",
    });
    expect(await within(card).findByText("In the *arr")).toBeTruthy();
  });

  it("does not offer to save a blank address, which the server would ignore", async () => {
    const stored = { ...off, address: "http://predatarr:9797" };
    const api = mockApi({
      "GET /instances": { status: 200, body: [INST] },
      "GET /instances/{id}/webhook": { status: 200, body: stored },
      "GET /instances/{id}/webhook/preview": {
        status: 200,
        body: { action: "none", changes: [], unmanaged: [] },
      },
      "PUT /instances/{id}/webhook": { status: 200, body: stored },
    });
    page();
    const card = await screen.findByRole("region", { name: "Webhook" });
    const field = await within(card).findByLabelText<HTMLInputElement>(
      "Address the *arr reaches predatarr at",
    );
    fireEvent.change(field, { target: { value: "" } });
    expect(within(card).queryByRole("button", { name: "Save address" })).toBeNull();
    fireEvent.submit(field.closest("form") as HTMLFormElement);
    expect(await within(card).findByText("Enter the address.")).toBeTruthy();
    expect(api.find("PUT", "/instances/7/webhook")).toHaveLength(0);
    expect(field.value).toBe("");
  });

  it("shows the last event and the *arr's refusal", async () => {
    const now = Math.floor(Date.now() / 1000);
    mockApi({
      "GET /instances": { status: 200, body: [INST] },
      "GET /instances/{id}/webhook": {
        status: 200,
        body: {
          ...off,
          level: "on",
          address: "http://predatarr:9797",
          entry: { ...off.entry, state: "error", last_error: "Unable to send test message" },
          last_event_at: now - 120,
          last_event_type: "Download",
          events_received: 4,
          events_ignored: 1,
        },
      },
      "GET /instances/{id}/webhook/preview": {
        status: 200,
        body: { action: "none", changes: [], unmanaged: [], blocked: null },
      },
    });
    page();
    const card = await screen.findByRole("region", { name: "Webhook" });
    expect(await within(card).findByText("Failed")).toBeTruthy();
    expect(within(card).getByText("Unable to send test message")).toBeTruthy();
    expect(within(card).getByText(/Import ·/)).toBeTruthy();
    expect(within(card).getByText("4 (1 not needed)")).toBeTruthy();
    expect(within(card).getByRole("button", { name: "Rotate secret" })).toBeTruthy();
  });
});

describe("Language formats panel", () => {
  const row = {
    profile_id: 1,
    profile_name: "HD-1080p",
    items: 12,
    language: "deu",
    language_name: "German",
    score_before: 0,
    score_after: 1000,
    scored_by: null,
    cutoff_before: 0,
    cutoff_after: 1000,
    upgrade_allowed_before: true,
    upgrade_allowed_after: true,
    language_before: "Original",
    language_after: "Any",
    fixable_after: true,
  };
  const plan = (mode: string) => ({
    mode,
    score: 1000,
    plan_hash: "abc123",
    in_sync: false,
    rows: [row],
    formats: [{ action: "create", name: "German Audio (predatarr)" }],
    profiles: [{ profile_id: 1, name: "HD-1080p", changes: ["cutoffFormatScore: 0 → 1000"] }],
    left: [],
    unmanaged: [],
    skipped: [],
    last_applied_at: null,
    last_error: null,
  });
  const preflight = { status: 200, body: { loaded: true, warnings: [], rows: [] } };
  const page = () =>
    renderPage(<InstanceDetailPage />, {
      path: "/instances/7?tab=preflight",
      route: "/instances/:id",
    });

  it("offers to switch on while off", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [INST] },
      "GET /instances/{id}/preflight": preflight,
      "GET /instances/{id}/formats": { status: 200, body: plan("off") },
    });
    page();
    const panel = await screen.findByRole("region", { name: "Language formats" });
    expect(
      await within(panel).findByText(/can make 1 of these profile and language work/),
    ).toBeTruthy();
    expect(within(panel).getByRole("link", { name: "Turn on in Settings" })).toBeTruthy();
    expect(within(panel).queryByRole("button", { name: "Apply the formats" })).toBeNull();
  });

  it("applies the plan it shows, by its hash", async () => {
    const api = mockApi({
      "GET /instances": { status: 200, body: [INST] },
      "GET /instances/{id}/preflight": preflight,
      "GET /instances/{id}/formats": { status: 200, body: plan("propose") },
      "POST /instances/{id}/formats/apply": {
        status: 200,
        body: { ...plan("propose"), in_sync: true, formats: [], profiles: [] },
      },
    });
    page();
    const panel = await screen.findByRole("region", { name: "Language formats" });
    expect(await within(panel).findByText("Original → Any")).toBeTruthy();
    expect(within(panel).getAllByText("0 → 1000")).toHaveLength(2);
    expect(
      within(panel).getByText(/Create the custom format German Audio \(predatarr\)/),
    ).toBeTruthy();
    fireEvent.click(within(panel).getByRole("button", { name: "Apply the formats" }));
    const dialog = await screen.findByRole("alertdialog", { name: "Change the *arr's profiles?" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Apply" }));
    await waitFor(() => expect(api.find("POST", "/instances/7/formats/apply")).toHaveLength(1));
    expect(api.find("POST", "/instances/7/formats/apply")[0]?.body).toEqual({
      plan_hash: "abc123",
    });
  });

  it("reads the delay plan again after the formats change, as its score comes from them", async () => {
    const delay = {
      mode: "propose",
      minutes: 60,
      default_profile: false,
      plan_hash: "d1",
      in_sync: false,
      blocked: "no_language_score",
      tags: [],
      default_uncovered: false,
      changes: [],
      left: [],
      managed: false,
      bypass_score: null,
      last_applied_at: null,
      last_error: null,
    };
    let formatsApplied = false;
    const api = mockApi({
      "GET /instances": { status: 200, body: [INST] },
      "GET /instances/{id}/preflight": preflight,
      "GET /instances/{id}/formats": { status: 200, body: plan("propose") },
      "GET /instances/{id}/delay": () => ({
        status: 200,
        body: formatsApplied ? { ...delay, blocked: null, bypass_score: 1000 } : delay,
      }),
      "POST /instances/{id}/formats/apply": () => {
        formatsApplied = true;
        return { status: 200, body: { ...plan("propose"), in_sync: true } };
      },
    });
    page();
    const panel = await screen.findByRole("region", { name: "Language formats" });
    expect(await screen.findByText(/No custom format scores a wanted language/)).toBeTruthy();
    fireEvent.click(await within(panel).findByRole("button", { name: "Apply the formats" }));
    const dialog = await screen.findByRole("alertdialog", { name: "Change the *arr's profiles?" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Apply" }));
    await waitFor(() => expect(api.find("POST", "/instances/7/formats/apply")).toHaveLength(1));
    await waitFor(() =>
      expect(screen.queryByText(/No custom format scores a wanted language/)).toBeNull(),
    );
  });
});

describe("Fix extra files", () => {
  it("shows the two fields and fixes them with what it showed", async () => {
    const current = { import_extra_files: false, extra_file_extensions: "nfo" };
    const api = mockApi({
      "GET /instances": { status: 200, body: [INST] },
      "GET /instances/{id}/preflight": {
        status: 200,
        body: { loaded: true, warnings: ["extras_not_imported"], rows: [] },
      },
      "GET /instances/{id}/formats": {
        status: 404,
        body: apiError("not_found"),
      },
      "GET /instances/{id}/extra-files": {
        status: 200,
        body: {
          applies: true,
          ok: false,
          current,
          proposed: { import_extra_files: true, extra_file_extensions: "nfo,srt" },
          changed_at: null,
          left: [],
        },
      },
      "POST /instances/{id}/extra-files/fix": {
        status: 200,
        body: { applies: true, ok: true, current, proposed: null, changed_at: 1, left: [] },
      },
    });
    renderPage(<InstanceDetailPage />, {
      path: "/instances/7?tab=preflight",
      route: "/instances/:id",
    });
    fireEvent.click(await screen.findByRole("button", { name: "Fix this in Radarr" }));
    const dialog = await screen.findByRole("alertdialog", {
      name: "Change Radarr's Media Management?",
    });
    expect(within(dialog).getByText(/“nfo” → “nfo,srt”/)).toBeTruthy();
    fireEvent.click(within(dialog).getByRole("button", { name: "Apply" }));
    await waitFor(() => expect(api.find("POST", "/instances/7/extra-files/fix")).toHaveLength(1));
    expect(api.find("POST", "/instances/7/extra-files/fix")[0]?.body).toEqual({
      expected: current,
    });
  });
});

describe("preflight warnings", () => {
  it("says when the *arr does not analyse video files, and how to fix it", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [INST] },
      "GET /instances/{id}/preflight": {
        status: 200,
        body: { loaded: true, warnings: ["media_info_off"], rows: [] },
      },
      "GET /instances/{id}/formats": { status: 404, body: apiError("not_found") },
    });
    renderPage(<InstanceDetailPage />, {
      path: "/instances/7?tab=preflight",
      route: "/instances/:id",
    });
    expect(await screen.findByText("The *arr does not analyse video files")).toBeTruthy();
    expect(screen.getByText(/turn on "Analyse video files" in Media Management/)).toBeTruthy();
  });

  it("says when the *arr holds PROPER files against language upgrades, and how many wait", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [INST] },
      "GET /instances/{id}/preflight": {
        status: 200,
        body: { loaded: true, warnings: ["propers_preferred"], rows: [], held_by_revision: 12 },
      },
      "GET /instances/{id}/formats": { status: 404, body: apiError("not_found") },
    });
    renderPage(<InstanceDetailPage />, {
      path: "/instances/7?tab=preflight",
      route: "/instances/:id",
    });
    expect(await screen.findByText("The *arr keeps PROPER and REPACK files")).toBeTruthy();
    expect(screen.getByText(/Set it to "Do not Prefer" in Media Management/)).toBeTruthy();
    expect(screen.getByText(/^12 items with the wrong audio wait behind such a file/)).toBeTruthy();
  });
});

describe("extra files fix", () => {
  it("asks before undoing the fix in Radarr", async () => {
    const api = mockApi({
      "GET /instances": { status: 200, body: [INST] },
      "GET /instances/{id}/preflight": {
        status: 200,
        body: { loaded: true, warnings: ["extras_not_imported"], rows: [] },
      },
      "GET /instances/{id}/extra-files": {
        status: 200,
        body: {
          applies: true,
          current: { import_extra_files: true, extra_file_extensions: "srt" },
          proposed: null,
          changed_at: 1_700_000_000,
        },
      },
      "POST /instances/{id}/extra-files/undo": { status: 200, body: { left: [] } },
    });
    renderPage(<InstanceDetailPage />, {
      path: "/instances/7?tab=preflight",
      route: "/instances/:id",
    });
    fireEvent.click(await screen.findByRole("button", { name: "Undo the fix" }));
    const asked = await screen.findByRole("alertdialog", { name: "Undo the fix in Radarr?" });
    expect(api.find("POST", "/instances/7/extra-files/undo")).toHaveLength(0);
    fireEvent.click(within(asked).getByRole("button", { name: "Undo the fix" }));
    await waitFor(() => expect(api.find("POST", "/instances/7/extra-files/undo")).toHaveLength(1));
  });
});

describe("Delay panel", () => {
  it("lists the tags it covers and applies the plan by its hash", async () => {
    const delay = {
      mode: "propose",
      minutes: 360,
      default_profile: false,
      plan_hash: "d1",
      in_sync: false,
      blocked: null,
      bypass_score: 500,
      action: "create",
      changes: [
        "Create the tag predatarr-delay",
        "Create a delay profile: 360 min, skipped from score 500",
      ],
      tags: [
        { label: "german", target: "German household", covered: true, why_not: null },
        {
          label: "english",
          target: "English",
          covered: false,
          why_not: "its target wants English",
        },
      ],
      default_uncovered: true,
      left: [],
      managed: false,
    };
    const api = mockApi({
      "GET /instances": { status: 200, body: [INST] },
      "GET /instances/{id}/preflight": {
        status: 200,
        body: { loaded: true, warnings: [], rows: [] },
      },
      "GET /instances/{id}/delay": { status: 200, body: delay },
      "POST /instances/{id}/delay/apply": { status: 200, body: { ...delay, in_sync: true } },
    });
    renderPage(<InstanceDetailPage />, {
      path: "/instances/7?tab=preflight",
      route: "/instances/:id",
    });
    const panel = await screen.findByRole("region", { name: "Delay for the wanted language" });
    expect(await within(panel).findByText(/Once applied, the \*arr waits 6 h before/)).toBeTruthy();
    expect(within(panel).getByText("Not covered")).toBeTruthy();
    expect(within(panel).getByText(/its target wants English/)).toBeTruthy();
    expect(within(panel).getByText(/Items without an assignment tag/)).toBeTruthy();
    fireEvent.click(within(panel).getByRole("button", { name: "Apply the delay" }));
    const dialog = await screen.findByRole("alertdialog", {
      name: "Change the *arr's delay profiles?",
    });
    fireEvent.click(within(dialog).getByRole("button", { name: "Apply" }));
    await waitFor(() => expect(api.find("POST", "/instances/7/delay/apply")).toHaveLength(1));
    expect(api.find("POST", "/instances/7/delay/apply")[0]?.body).toEqual({ plan_hash: "d1" });
  });

  it.each([
    [true, 1],
    [false, 0],
  ])("offers Remove while off only if something is left (%s)", async (managed, count) => {
    mockApi({
      "GET /instances": { status: 200, body: [INST] },
      "GET /instances/{id}/preflight": {
        status: 200,
        body: { loaded: true, warnings: [], rows: [] },
      },
      "GET /instances/{id}/delay": {
        status: 200,
        body: {
          mode: "off",
          minutes: 360,
          default_profile: false,
          plan_hash: "d1",
          in_sync: true,
          blocked: null,
          bypass_score: 500,
          action: "none",
          changes: [],
          tags: [],
          default_uncovered: false,
          left: [],
          managed,
        },
      },
    });
    renderPage(<InstanceDetailPage />, {
      path: "/instances/7?tab=preflight",
      route: "/instances/:id",
    });
    const panel = await screen.findByRole("region", { name: "Delay for the wanted language" });
    await within(panel).findByText(/^The delay is off/);
    expect(
      within(panel).queryAllByRole("button", { name: "Remove predatarr's delay" }),
    ).toHaveLength(count);
  });

  it("keeps showing a failed write, and when the last one worked", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [INST] },
      "GET /instances/{id}/preflight": {
        status: 200,
        body: { loaded: true, warnings: [], rows: [] },
      },
      "GET /instances/{id}/delay": {
        status: 200,
        body: {
          mode: "auto",
          minutes: 360,
          default_profile: false,
          plan_hash: "d1",
          in_sync: false,
          blocked: null,
          bypass_score: 500,
          action: "update",
          changes: [],
          tags: [],
          default_uncovered: false,
          left: [],
          managed: true,
          last_applied_at: 1_700_000_000,
          last_error: "instance_unreachable",
        },
      },
    });
    renderPage(<InstanceDetailPage />, {
      path: "/instances/7?tab=preflight",
      route: "/instances/:id",
    });
    const panel = await screen.findByRole("region", { name: "Delay for the wanted language" });
    expect(await within(panel).findByText("The last change failed")).toBeTruthy();
    expect(within(panel).queryByText("instance_unreachable")).toBeNull();
    expect(within(panel).getByText(/Last changed in the \*arr/)).toBeTruthy();
  });

  it.each([
    ["off", false, /^The delay is off\. Switched on, the \*arr would wait 6 h before/],
    ["propose", true, /^The \*arr waits 6 h before/],
    ["auto", true, /^The \*arr waits 6 h before/],
  ])("states the wait as fact only once it is written (%s)", async (mode, in_sync, text) => {
    mockApi({
      "GET /instances": { status: 200, body: [INST] },
      "GET /instances/{id}/preflight": {
        status: 200,
        body: { loaded: true, warnings: [], rows: [] },
      },
      "GET /instances/{id}/delay": {
        status: 200,
        body: {
          mode,
          minutes: 360,
          default_profile: false,
          plan_hash: "d1",
          in_sync,
          blocked: null,
          bypass_score: 500,
          action: "none",
          changes: [],
          tags: [],
          default_uncovered: false,
          left: [],
        },
      },
    });
    renderPage(<InstanceDetailPage />, {
      path: "/instances/7?tab=preflight",
      route: "/instances/:id",
    });
    const panel = await screen.findByRole("region", { name: "Delay for the wanted language" });
    expect(await within(panel).findByText(text)).toBeTruthy();
  });
});

describe("Health from the *arr", () => {
  it("lists the checks with what they break and says when searches are held back", async () => {
    const inst = instance({
      id: 7,
      name: "Movies",
      health: {
        errors: 1,
        warnings: 1,
        gate: true,
        first: "No indexers available with RSS sync enabled",
      },
    });
    mockApi({
      "GET /instances": { status: 200, body: [inst] },
      "GET /instances/{id}/health": {
        status: 200,
        body: {
          fetched_at: Math.floor(Date.now() / 1000) - 30,
          last_error: null,
          gate: true,
          items: [
            {
              source: "IndexerSearchCheck",
              type: "warning",
              message: "No indexers available with Automatic Search enabled",
              wiki_url: "https://wiki.servarr.com/radarr/system#no-indexers",
              affects: "search",
            },
          ],
        },
      },
    });
    renderPage(<InstanceDetailPage />, { path: "/instances/7", route: "/instances/:id" });
    const card = await screen.findByRole("region", { name: "Health (from Radarr)" });
    expect(await within(card).findByText("Searches find nothing")).toBeTruthy();
    expect(within(card).getByRole("link", { name: "What to do" }).getAttribute("href")).toBe(
      "https://wiki.servarr.com/radarr/system#no-indexers",
    );
    expect(within(card).getByText(/Automatic searches are held back/)).toBeTruthy();
    // The instance's alert says it too.
    expect(screen.getByText("Radarr reports 1 error, 1 warning")).toBeTruthy();
  });
});

describe("what to try after a failed connection", () => {
  it("adds the cure for the code under the failure, and none for a code without one", async () => {
    mockApi({
      "GET /instances": { status: 200, body: [INST] },
      "POST /instances/{id}/test": {
        status: 200,
        body: { ok: false, code: "instance_auth_failed", message: null },
      },
    });
    renderPage(<InstanceDetailPage />, { path: "/instances/7", route: "/instances/:id" });
    const card = (await screen.findByRole("heading", { name: "Connection" }))
      .parentElement as HTMLElement;
    fireEvent.click(within(card).getByRole("button", { name: "Test connection" }));
    expect(await within(card).findByText(/Copy the key again from Settings/)).toBeTruthy();
  });

  it("lets the typed API key be shown before testing", async () => {
    mockApi({});
    renderPage(<InstanceForm open onOpenChange={() => {}} />);
    const key = screen.getByLabelText("API key");
    expect(key).toHaveProperty("type", "password");
    fireEvent.click(screen.getByRole("button", { name: "Show the typed value" }));
    expect(key).toHaveProperty("type", "text");
  });
});
