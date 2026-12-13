import { describe, expect, it } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { Inspector } from "./components/Inspector";
import { createFixtureClient } from "./ipc/client";
import { fixtureRecords } from "./ipc/fixture";

// The details panel's sections must have distinct keys. Transcript and Text
// on screen once shared the item id as key; when a download finished and the
// file arrived (Text on screen appears), React left the old Transcript
// section in place, so it was shown again after each refresh.
describe("Details panel sections", () => {
  it("shows one Transcript section when the file arrives after a download", async () => {
    const base = createFixtureClient();
    const video = fixtureRecords().find(
      (r) => !r.removed && r.fileName !== null,
    )!;
    let withFile = false;
    const client = {
      ...base,
      getItem: async (id: string) => {
        const d = await base.getItem(id);
        return withFile ? d : { ...d, assets: [] };
      },
    };
    const props = {
      client,
      itemId: video.id,
      selectedCount: 1,
      drawer: false,
      onClose: () => {},
      transcripts: base,
      screenText: base,
    };
    const { rerender } = render(<Inspector {...props} refreshKey={0} />);
    await screen.findByTestId("inspector-transcripts");
    for (let k = 1; k <= 4; k++) {
      withFile = k % 2 === 1;
      rerender(<Inspector {...props} refreshKey={k} />);
      await waitFor(() =>
        expect(screen.queryAllByTestId("inspector-media")).toHaveLength(
          withFile ? 1 : 0,
        ),
      );
      await new Promise((r) => setTimeout(r, 50));
      expect(screen.getAllByTestId("inspector-transcripts")).toHaveLength(1);
    }
  });
});

describe("Details panel errors", () => {
  it("a failed read can be tried again for the same item (REVIEW_ASTRA S4)", async () => {
    const base = createFixtureClient();
    const video = fixtureRecords().find((r) => !r.removed)!;
    let calls = 0;
    const client = {
      ...base,
      getItem: async (id: string) => {
        calls++;
        if (calls === 1) throw { code: "INTERNAL_ERROR", message: "x" };
        return base.getItem(id);
      },
    };
    render(<Inspector client={client} itemId={video.id} selectedCount={1} drawer={false} onClose={() => {}} />);
    const err = await screen.findByTestId("inspector-error");
    expect(err).toHaveTextContent("Nothing was changed");
    fireEvent.click(screen.getByTestId("inspector-retry"));
    await waitFor(() => expect(screen.queryByTestId("inspector-error")).toBeNull());
    expect(calls).toBe(2);
  });
});
