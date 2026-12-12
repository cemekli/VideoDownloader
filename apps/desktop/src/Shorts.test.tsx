import { describe, expect, it, vi } from "vitest";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import contract from "@fixtures/ipc-contract.json";
import { ShortsView } from "./components/ShortsView";
import { ShortEditor, clipTime, rangeProblem } from "./components/ShortEditor";
import { createFixtureClient } from "./ipc/client";
import { fixtureAssetId } from "./ipc/fixture";

// STATE.md F9.2 (SHO-01…03, 07, 09, 12) against the fixture backend: the
// Shorts screen, the range editor and the clip actions. The rendering
// itself is tested in Rust (crates/vv-engine/tests/shorts.rs) and the
// commands in apps/desktop/src-tauri/tests/ipc.rs.

/** "Holiday clip", a 12 s local video. */
const LOCAL = "00000000-0000-4000-8000-000000000005";
/** A bookmark with no file. */
const BOOKMARK = "00000000-0000-4000-8000-000000000002";

const keys = (o: object) => Object.keys(o).sort();

describe("range rules", () => {
  it("shows tenths and refuses short, long and past-the-end ranges", () => {
    expect(clipTime(61_500)).toBe("1:01.5");
    expect(rangeProblem(0, 4_999, null)).toMatch(/at least 0:05/);
    expect(rangeProblem(0, 180_001, null)).toMatch(/at most 3:00/);
    expect(rangeProblem(0, 13_000, 12_000)).toMatch(/after the video ends/);
    expect(rangeProblem(1_000, 61_000, 120_000)).toBeNull();
  });
});

describe("fixture shorts", () => {
  it("answers with the contract shapes and errors", async () => {
    const c = createFixtureClient();
    const s = await c.createShort({ itemId: LOCAL, assetId: fixtureAssetId(LOCAL), startMs: 1_000, endMs: 9_000, title: "  Kısa  ", framing: "manual", position: 2_000 });
    expect(keys(s)).toEqual(keys(contract.commands.create_short.response));
    expect(s.title).toBe("Kısa");
    expect(s.position).toBe(1000);
    expect(keys(await c.listShorts())).toEqual(keys(contract.commands.list_shorts.response));
    const r = await c.renderShort(s.id);
    expect(r.status).toBe("queued");
    expect(r.job?.kind).toBe("render_short");
    await expect(c.updateShort({ ...s, description: null })).rejects.toMatchObject({ code: "REVISION_CONFLICT" });
    expect((await c.cancelShort(s.id)).status).toBe("draft");
    await expect(c.createShort({ itemId: LOCAL, assetId: fixtureAssetId(LOCAL), startMs: 0, endMs: 13_000, title: "x", framing: "blur", position: null })).rejects.toMatchObject({ code: "INPUT_REJECTED" });
    await expect(c.createShort({ itemId: BOOKMARK, assetId: fixtureAssetId(BOOKMARK), startMs: 0, endMs: 6_000, title: "x", framing: "blur", position: null })).rejects.toMatchObject({ code: "FILE_MISSING" });
    await expect(c.revealShort(s.id)).rejects.toMatchObject({ code: "FILE_MISSING" });
    expect((await c.deleteShort(s.id)).shorts).toEqual([]);
  });
});

describe("Shorts screen", () => {
  it("starts empty, with the rights note (SHO-12)", async () => {
    render(<ShortsView client={createFixtureClient()} notify={vi.fn()} />);
    expect(await screen.findByTestId("shorts-empty")).toHaveTextContent("Make a short");
    expect(screen.getByTestId("shorts-legal")).toHaveTextContent("right to use");
  });

  it("makes a clip, plays it, and deletes it", async () => {
    const user = userEvent.setup();
    const client = createFixtureClient();
    const notify = vi.fn();
    const s = await client.createShort({ itemId: LOCAL, assetId: fixtureAssetId(LOCAL), startMs: 2_000, endMs: 10_000, title: "Tatil", framing: "blur", position: null });
    render(<ShortsView client={client} notify={notify} />);
    const row = await screen.findByTestId("short-row");
    expect(row).toHaveAttribute("data-status", "draft");
    expect(within(row).getByTestId("short-range")).toHaveTextContent("0:02 – 0:10 (0:08)");
    expect(row).toHaveTextContent("From Holiday clip");
    await user.click(within(row).getByTestId("short-make"));
    expect(notify).toHaveBeenCalledWith(expect.stringContaining("Making “Tatil”"));
    await waitFor(() => expect(screen.getByTestId("short-row")).toHaveAttribute("data-status", "ready"), { timeout: 5_000 });
    await user.click(screen.getByTestId("short-play"));
    expect(screen.getByTestId("short-player-video")).toHaveAttribute("src", expect.stringContaining("/fixture-media/"));
    await user.click(screen.getByTestId("short-player-close"));
    await user.click(screen.getByTestId("short-reveal"));
    await user.click(screen.getByTestId("short-delete"));
    await user.click(within(screen.getByTestId("confirm-dialog")).getByRole("button", { name: "Delete" }));
    expect(await screen.findByTestId("shorts-empty")).toBeInTheDocument();
    expect((await client.listShorts()).shorts.map((x) => x.id)).not.toContain(s.id);
  });

  it("stops a clip being made", async () => {
    const user = userEvent.setup();
    const client = createFixtureClient();
    const s = await client.createShort({ itemId: LOCAL, assetId: fixtureAssetId(LOCAL), startMs: 0, endMs: 6_000, title: "Dur", framing: "center", position: null });
    await client.renderShort(s.id);
    render(<ShortsView client={client} notify={vi.fn()} />);
    const row = await screen.findByTestId("short-row");
    expect(within(row).getByTestId("short-progress")).toBeInTheDocument();
    expect(within(row).queryByTestId("short-edit")).toBeNull();
    await user.click(within(row).getByTestId("short-cancel"));
    await waitFor(() => expect(screen.getByTestId("short-row")).toHaveAttribute("data-status", "draft"));
  });

  it("marks a changed clip as stale and keeps a clip whose source was removed (SHO-07)", async () => {
    const user = userEvent.setup();
    const client = createFixtureClient();
    const s = await client.createShort({ itemId: LOCAL, assetId: fixtureAssetId(LOCAL), startMs: 0, endMs: 6_000, title: "Eski", framing: "blur", position: null });
    await client.renderShort(s.id);
    await waitFor(async () => expect((await client.listShorts()).shorts[0]!.status).toBe("ready"), { timeout: 5_000 });
    await client.updateShort({ id: s.id, startMs: 1_000, endMs: 6_000, title: "Eski", description: "", framing: "blur", position: null });
    await client.removeItems([LOCAL]);
    render(<ShortsView client={client} notify={vi.fn()} />);
    const row = await screen.findByTestId("short-row");
    expect(row).toHaveAttribute("data-status", "stale");
    expect(within(row).getByTestId("short-source-gone")).toBeInTheDocument();
    // The made file still plays; it can't be made again or re-cut.
    expect(within(row).getByTestId("short-play")).toBeInTheDocument();
    expect(within(row).queryByTestId("short-make")).toBeNull();
    expect(within(row).queryByTestId("short-edit")).toBeNull();
    await user.click(within(row).getByTestId("short-play"));
    expect(screen.getByTestId("short-player")).toBeInTheDocument();
  });
});

describe("Short editor", () => {
  it("picks a range with fine steps and saves and makes it", async () => {
    const user = userEvent.setup();
    const client = createFixtureClient();
    const onSaved = vi.fn();
    render(<ShortEditor client={client} target={{ kind: "new", itemId: LOCAL, title: "Holiday clip" }} onClose={vi.fn()} onSaved={onSaved} />);
    // A new clip is 30 s or the whole video (12 s).
    await waitFor(() => expect(screen.getByTestId("short-end")).toHaveAttribute("data-ms", "12000"));
    expect(screen.getByTestId("short-title")).toHaveValue("Holiday clip");
    for (let i = 0; i < 4; i++) await user.click(screen.getByTestId("short-start-later"));
    expect(screen.getByTestId("short-start")).toHaveTextContent("0:02.0");
    expect(screen.getByTestId("short-length")).toHaveTextContent("0:10.0");
    // Too short: saving is off and the reason is shown.
    for (let i = 0; i < 12; i++) await user.click(screen.getByTestId("short-end-earlier"));
    expect(screen.getByTestId("short-range-problem")).toHaveTextContent("at least 0:05");
    expect(screen.getByTestId("short-save-make")).toBeDisabled();
    for (let i = 0; i < 4; i++) await user.click(screen.getByTestId("short-end-later"));
    expect(screen.queryByTestId("short-range-problem")).toBeNull();
    // The end can't go past the video.
    for (let i = 0; i < 20; i++) await user.click(screen.getByTestId("short-end-later"));
    expect(screen.getByTestId("short-end")).toHaveAttribute("data-ms", "12000");
    await user.selectOptions(screen.getByTestId("short-framing"), "manual");
    expect(screen.getByTestId("short-position")).toBeInTheDocument();
    await user.clear(screen.getByTestId("short-title"));
    expect(screen.getByTestId("short-save")).toBeDisabled();
    await user.type(screen.getByTestId("short-title"), "Deniz");
    await user.click(screen.getByTestId("short-save-make"));
    await waitFor(() => expect(onSaved).toHaveBeenCalled());
    const [saved, made] = onSaved.mock.calls[0]!;
    expect(made).toBe(true);
    expect(saved).toMatchObject({ title: "Deniz", startMs: 2_000, endMs: 12_000, framing: "manual", position: 500, status: "queued" });
  });

  it("edits a saved clip's title and description", async () => {
    const user = userEvent.setup();
    const client = createFixtureClient();
    const s = await client.createShort({ itemId: LOCAL, assetId: fixtureAssetId(LOCAL), startMs: 0, endMs: 6_000, title: "İlk", framing: "blur", position: null });
    const onSaved = vi.fn();
    render(<ShortEditor client={client} target={{ kind: "edit", short: s }} onClose={vi.fn()} onSaved={onSaved} />);
    await user.type(await screen.findByTestId("short-description"), "Plaj");
    await user.click(screen.getByTestId("short-save"));
    await waitFor(() => expect(onSaved).toHaveBeenCalledWith(expect.objectContaining({ description: "Plaj", status: "draft" }), false));
  });

  it("explains that a bookmark needs a downloaded video", async () => {
    render(<ShortEditor client={createFixtureClient()} target={{ kind: "new", itemId: BOOKMARK, title: "Tarif" }} onClose={vi.fn()} onSaved={vi.fn()} />);
    expect(await screen.findByTestId("short-no-video")).toHaveTextContent("downloaded video");
    expect(screen.queryByTestId("short-save")).toBeNull();
  });
});
