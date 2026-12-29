import { fireEvent, screen, waitFor } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { mockApi } from "../../test/mockApi";
import { currentLocation, renderPage } from "../../test/render";
import { OwnNzbButton } from "./OwnNzb";
import { isNzbName, readNzbFile } from "./ownNzb";

const NZB = '<?xml version="1.0"?><nzb xmlns="http://www.newzbin.com/DTD/2003/nzb"></nzb>';
const ADDED = {
  "POST /nzb-library/own": { status: 201, body: { id: 9, folder_id: 2, offline: null } },
  "PUT /nzb-library/{id}/offline": { status: 200, body: {} },
};

describe("reading an NZB file", () => {
  it("takes an .nzb file and names it by its file", async () => {
    expect(isNzbName("A.Film.NZB")).toBe(true);
    expect(isNzbName("film.mkv")).toBe(false);
    const read = await readNzbFile(new File([NZB], "A.Film.nzb"));
    expect(read).toEqual({ text: NZB, name: "A.Film" });
    // The server counts characters, not UTF-16 units, and refuses half an emoji.
    const long = await readNzbFile(new File([NZB], `${"😀".repeat(300)}.nzb`));
    expect(typeof long !== "string" && [...long.name]).toEqual(Array(255).fill("😀"));
  });

  it("refuses what is empty, too large or no NZB, saying why", async () => {
    expect(await readNzbFile(new File([], "x.nzb"))).toMatch(/empty/);
    expect(await readNzbFile(new File(["<html/>"], "x.nzb"))).toMatch(/not an NZB/);
    const big = new File(["x"], "x.nzb");
    Object.defineProperty(big, "size", { value: 17 * 1024 * 1024 });
    expect(await readNzbFile(big)).toMatch(/larger/);
  });
});

describe("Add your own NZB", () => {
  it("adds pasted text under the typed name", async () => {
    const api = mockApi(ADDED);
    renderPage(<OwnNzbButton />);
    fireEvent.click(screen.getByRole("button", { name: "Add your own NZB" }));
    fireEvent.change(await screen.findByLabelText("Where it is"), { target: { value: "text" } });
    fireEvent.change(screen.getByLabelText("NZB text"), { target: { value: NZB } });
    fireEvent.change(screen.getByLabelText("Name"), { target: { value: " My film " } });
    fireEvent.click(screen.getByRole("button", { name: "Add" }));
    await waitFor(() => expect(api.find("POST", "/nzb-library/own")).toHaveLength(1));
    expect(api.find("POST", "/nzb-library/own")[0]?.body).toEqual({ text: NZB, name: "My film" });
    await waitFor(() => expect(currentLocation()).toBe("/nzb-library?folder=2"));
    expect(api.find("PUT", "/nzb-library/9/offline")).toHaveLength(1);
  });

  it("only saves the NZB when no download is asked for", async () => {
    const api = mockApi(ADDED);
    renderPage(<OwnNzbButton />);
    fireEvent.click(screen.getByRole("button", { name: "Add your own NZB" }));
    fireEvent.change(await screen.findByLabelText("Where it is"), { target: { value: "text" } });
    fireEvent.change(screen.getByLabelText("NZB text"), { target: { value: NZB } });
    fireEvent.click(screen.getByRole("checkbox", { name: /Download it to this server/ }));
    fireEvent.click(screen.getByRole("button", { name: "Add" }));
    await waitFor(() => expect(currentLocation()).toBe("/nzb-library?folder=2"));
    expect(api.find("PUT", "/nzb-library/9/offline")).toHaveLength(0);
  });

  it("adds an address, and shows the server's refusal", async () => {
    const api = mockApi({
      "POST /nzb-library/own": {
        status: 400,
        body: {
          error: {
            code: "invalid_request",
            message: "That is not an https address.",
            request_id: "x",
          },
        },
      },
      "GET /proxies": { status: 200, body: [{ id: 3, name: "Home VPN" }] },
    });
    renderPage(<OwnNzbButton />);
    fireEvent.click(screen.getByRole("button", { name: "Add your own NZB" }));
    fireEvent.change(await screen.findByLabelText("Where it is"), { target: { value: "address" } });
    fireEvent.change(screen.getByLabelText("Address"), {
      target: { value: "http://x.example/a.nzb" },
    });
    fireEvent.change(await screen.findByLabelText("Proxy"), { target: { value: "3" } });
    fireEvent.click(screen.getByRole("button", { name: "Add" }));
    expect(await screen.findByText(/not an https address/)).toBeTruthy();
    expect(api.find("POST", "/nzb-library/own")[0]?.body).toEqual({
      url: "http://x.example/a.nzb",
      proxy: 3,
    });
  });

  it("starts at once with a file dropped on the page", async () => {
    const api = mockApi(ADDED);
    renderPage(<OwnNzbButton />);
    const file = new File([NZB], "Dropped.nzb");
    const drop = new Event("drop", { cancelable: true }) as Event & { dataTransfer?: unknown };
    drop.dataTransfer = { types: ["Files"], files: [file] };
    window.dispatchEvent(drop);
    await waitFor(() => expect(api.find("POST", "/nzb-library/own")).toHaveLength(1));
    expect(api.find("POST", "/nzb-library/own")[0]?.body).toEqual({ text: NZB, name: "Dropped" });
    expect(drop.defaultPrevented).toBe(true);
  });
  it("takes a second dropped file after the first could not be read", async () => {
    const api = mockApi(ADDED);
    renderPage(<OwnNzbButton />);
    const dropFile = (file: File) => {
      const drop = new Event("drop", { cancelable: true }) as Event & { dataTransfer?: unknown };
      drop.dataTransfer = { types: ["Files"], files: [file] };
      window.dispatchEvent(drop);
    };
    dropFile(new File([], "Empty.nzb"));
    expect(await screen.findByText("That file is empty.")).toBeTruthy();
    // Also when another source was picked meanwhile: the drop is a file.
    fireEvent.change(screen.getByLabelText("Where it is"), { target: { value: "text" } });
    dropFile(new File([NZB], "Right.nzb"));
    await waitFor(() => expect(api.find("POST", "/nzb-library/own")).toHaveLength(1));
    expect(api.find("POST", "/nzb-library/own")[0]?.body).toEqual({ text: NZB, name: "Right" });
  });

  it("sends no name of its own for a file named only .nzb", async () => {
    const api = mockApi(ADDED);
    renderPage(<OwnNzbButton />);
    const drop = new Event("drop", { cancelable: true }) as Event & { dataTransfer?: unknown };
    drop.dataTransfer = { types: ["Files"], files: [new File([NZB], " .nzb")] };
    window.dispatchEvent(drop);
    await waitFor(() => expect(api.find("POST", "/nzb-library/own")).toHaveLength(1));
    expect(api.find("POST", "/nzb-library/own")[0]?.body).toEqual({ text: NZB });
  });
});
