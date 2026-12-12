import { describe, expect, it, vi } from "vitest";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { HighlightApiBlock, ItemHighlights } from "./components/Highlights";
import { createFixtureClient } from "./ipc/client";

// STATE.md F9.4, SPEC SHO-11, SHO-13, AI-D02, AI-D05, AI-D07 against the
// fixture backend: the Shorts chat API is its own setting and asks before
// another computer (with what is and isn't sent); suggestions need a
// transcript; an accepted one is a draft clip, never a made video; a
// decided range is not suggested again. The checks on the model's answers
// are tested in Rust (crates/vv-engine/tests/highlights.rs, ipc.rs).

const LOCAL = "00000000-0000-4000-8000-000000000005";

async function withTranscript() {
  const client = createFixtureClient();
  await client.transcribeLocally(LOCAL, "whisper-base", "tr");
  await waitFor(async () => expect((await client.listTranscripts(LOCAL)).transcripts[0]?.status).toBe("ready"), { timeout: 8_000 });
  return client;
}

describe("Shorts AI setting (F9.4)", () => {
  it("is separate from tag suggestions and asks before sending text elsewhere", async () => {
    const user = userEvent.setup();
    const client = createFixtureClient();
    render(<HighlightApiBlock client={client} notify={vi.fn()} />);
    const block = await screen.findByTestId("highlight-api");
    expect(block).toHaveAttribute("data-state", "none");
    expect(within(block).getByTestId("highlight-api-url")).toHaveValue("https://openrouter.ai/api/v1");
    expect(within(block).getByTestId("highlight-api-private")).toBeChecked();
    expect(within(block).getByTestId("highlight-api-save")).toBeDisabled();
    await user.type(within(block).getByTestId("highlight-api-model"), "google/gemini-2.5-flash");
    await user.type(within(block).getByTestId("highlight-api-key"), "sk-or-test");
    await user.click(within(block).getByTestId("highlight-api-save"));

    // Another computer: what goes there and what never does (AI-D01, AI-D02).
    const dialog = await screen.findByTestId("confirm-dialog");
    expect(dialog).toHaveTextContent("https://openrouter.ai/api/v1 is not this PC");
    expect(dialog).toHaveTextContent("google/gemini-2.5-flash");
    expect(dialog).toHaveTextContent("Sent: the video's title and its transcript lines");
    expect(dialog).toHaveTextContent("Never sent: the video, its sound or pictures");
    expect(dialog).toHaveTextContent("only providers that keep no data");
    await user.click(within(dialog).getByText("Cancel"));
    expect((await client.getHighlightApi()).api).toBeNull();

    await user.click(within(block).getByTestId("highlight-api-save"));
    await user.click(within(await screen.findByTestId("confirm-dialog")).getByText("Allow and check"));
    expect(await within(block).findByTestId("highlight-api-summary")).toHaveTextContent("google/gemini-2.5-flash at https://openrouter.ai/api/v1.");
    expect(block).toHaveTextContent("A key is kept in the system's credential store.");
    expect(block).toHaveTextContent("Only providers that keep no data.");
    const s = await client.getHighlightApi();
    expect(s.api).toMatchObject({ local: false, hasKey: true, privateRouting: true });
    // Tag suggestions keep their own (unset) API.
    expect((await client.getTagSuggest()).api).toBeNull();
    expect(JSON.stringify(s)).not.toContain("sk-or-test");
  });

  it("offers the API's own model list and still takes any name", async () => {
    const user = userEvent.setup();
    const client = createFixtureClient();
    const ask = vi.spyOn(client, "listChatModels");
    render(<HighlightApiBlock client={client} notify={vi.fn()} />);
    const block = await screen.findByTestId("highlight-api");
    // Read once when the form opens, from the address shown.
    expect(await within(block).findByTestId("highlight-models-status")).toHaveTextContent("3 models from this API");
    expect(ask).toHaveBeenCalledWith("https://openrouter.ai/api/v1", null);
    const model = within(block).getByTestId("highlight-api-model");
    expect(model).toHaveAttribute("list", "highlight-models");
    const options = [...block.querySelectorAll("#highlight-models option")];
    expect(options.map((o) => o.getAttribute("value"))).toEqual(["acme/tiny-chat", "deepseek/deepseek-v4.1-flash", "google/gemini-2.5-flash"]);
    expect(options[2]).toHaveTextContent("Google: Gemini 2.5 Flash · 1,049k context");
    expect(options[0]).toHaveTextContent("no JSON schema");

    // A model that doesn't say it follows a schema gets a word of warning.
    await user.type(model, "acme/tiny-chat");
    expect(within(block).getByTestId("highlight-model-unstructured")).toBeInTheDocument();
    await user.clear(model);
    await user.type(model, "deepseek/deepseek-v4.1-flash");
    expect(within(block).queryByTestId("highlight-model-unstructured")).toBeNull();

    // A wrong key or an address that can't be read: the name can still be typed.
    await user.type(within(block).getByTestId("highlight-api-key"), "wrong");
    await user.click(within(block).getByTestId("highlight-models-load"));
    expect(await within(block).findByTestId("highlight-models-status")).toHaveTextContent("Couldn't read the model list");
    expect(ask).toHaveBeenLastCalledWith("https://openrouter.ai/api/v1", "wrong");
    expect(model).not.toHaveAttribute("list");
    const url = within(block).getByTestId("highlight-api-url");
    await user.clear(within(block).getByTestId("highlight-api-key"));
    await user.clear(url);
    await user.type(url, "http://localhost:11434/v1");
    await user.tab();
    await waitFor(() => expect(ask).toHaveBeenLastCalledWith("http://localhost:11434/v1", null));
    expect(await within(block).findByTestId("highlight-models-status")).toHaveTextContent("3 models");
    expect(model).toHaveValue("deepseek/deepseek-v4.1-flash");
  });
});

describe("Highlights in a video's details (F9.4)", () => {
  it("needs a transcript first (SHO-13)", async () => {
    const client = createFixtureClient();
    await client.setHighlightApi("http://localhost:11434/v1", "qwen3.5:9b", null, false, false);
    render(<ItemHighlights client={client} itemId={LOCAL} />);
    expect(await screen.findByTestId("highlights-no-transcript")).toHaveTextContent("Get one in Transcript above first.");
    expect(screen.queryByTestId("highlights-ask")).toBeNull();
  });

  it("says where to set the API", async () => {
    const client = await withTranscript();
    render(<ItemHighlights client={client} itemId={LOCAL} />);
    expect(await screen.findByTestId("highlights-no-api")).toHaveTextContent("Settings → Shorts AI");
    expect(screen.queryByTestId("highlights-ask")).toBeNull();
    // Set in Settings while the details stay open: the section turns on.
    await client.setHighlightApi("http://localhost:11434/v1", "qwen3.5:9b", null, false, false);
    expect(await screen.findByTestId("highlights-ask", {}, { timeout: 5_000 })).toBeEnabled();
    expect(screen.queryByTestId("highlights-no-api")).toBeNull();
  }, 15_000);

  it("suggests, makes a draft of an accepted moment and doesn't suggest decided ranges again", async () => {
    const user = userEvent.setup();
    const client = await withTranscript();
    await client.setHighlightApi("http://localhost:11434/v1", "qwen3.5:9b", null, false, false);
    const onOpenShorts = vi.fn();
    render(<ItemHighlights client={client} itemId={LOCAL} onOpenShorts={onOpenShorts} />);
    await user.click(await screen.findByTestId("highlights-ask"));
    const item = await screen.findByTestId("highlight", {}, { timeout: 5_000 });
    expect(within(item).getByTestId("highlight-title")).toHaveTextContent("Moment 1");
    expect(within(item).getByTestId("highlight-quote")).toHaveTextContent("Günaydın, deniz kenarındayız.");
    expect(item).toHaveTextContent("0:00 – 0:09");
    expect(screen.getByTestId("highlights-run")).toHaveTextContent(/characters sent to qwen3\.5:9b in 1 request\(s\).*1 of 1 suggestions passed the checks/);

    // The same question again: nothing is sent (AI-D05).
    expect((await client.suggestHighlights(LOCAL, (await client.listTranscripts(LOCAL)).transcripts[0]!.id, false)).outcome).toBe("current");

    await user.click(within(item).getByTestId("highlight-accept"));
    expect(await screen.findByTestId("highlight-accepted")).toHaveTextContent("Draft on the Shorts screen.");
    expect(screen.getByTestId("highlights-note")).toHaveTextContent("is a draft on the Shorts screen");
    const shorts = (await client.listShorts()).shorts;
    expect(shorts).toHaveLength(1);
    expect(shorts[0]).toMatchObject({ origin: "ai_accepted", status: "draft", startMs: 0, endMs: 9_500, title: "Moment 1", job: null });
    expect(shorts[0]!.captions).not.toBeNull();
    await user.click(screen.getByTestId("highlight-open-shorts"));
    expect(onOpenShorts).toHaveBeenCalled();

    // Asked again: the taken range does not come back.
    await user.click(screen.getByTestId("highlights-ask"));
    expect(await screen.findByTestId("highlights-none", {}, { timeout: 5_000 })).toHaveTextContent("No moment passed the checks.");
    expect(screen.getAllByTestId("highlight")).toHaveLength(1);
  }, 20_000);
});
