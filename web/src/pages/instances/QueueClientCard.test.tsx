import { fireEvent, screen, waitFor } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { instance } from "../../test/fixtures";
import { mockApi } from "../../test/mockApi";
import { renderPage } from "../../test/render";
import { QueueClientCard } from "./QueueClientCard";

const unlinked = {
  client_id: null,
  client_name: null,
  suggested_client_id: 3,
  read_at: null,
  error: null,
  paused: null,
  held: null,
  speed_bps: null,
  free_bytes: null,
  left_bytes: null,
  items: null,
};

describe("download client queue", () => {
  it("offers the *arr's own client and shows what its queue says", async () => {
    const api = mockApi({
      "GET /instances/{id}/queue-client": { status: 200, body: unlinked },
      "GET /download-clients": { status: 200, body: [{ id: 3, name: "SAB" }] },
      "PUT /instances/{id}/queue-client": {
        status: 200,
        body: {
          ...unlinked,
          client_id: 3,
          client_name: "SAB",
          suggested_client_id: null,
          read_at: Math.floor(Date.now() / 1000),
          paused: true,
          held: "paused",
          speed_bps: 0,
          free_bytes: 1 << 30,
          left_bytes: 2 << 30,
          items: 4,
        },
      },
    });
    renderPage(<QueueClientCard inst={instance({ id: 7 })} />);
    fireEvent.click(await screen.findByRole("button", { name: /Use SAB/ }));
    await waitFor(() => expect(api.find("PUT", "/instances/7/queue-client")).toHaveLength(1));
    expect(await screen.findByText(/Paused\. 4 in its queue/)).toBeTruthy();
  });
});
