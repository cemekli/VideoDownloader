// Fixture highlight suggestions for Shorts (STATE.md F9.4, ADR-0043). Same
// shapes and errors as the backend (`highlight_commands.rs`). The "model"
// is a fixed rule: up to three moments that start at a third of the
// transcript each and run about 20 s, on whole lines, with the first words
// of their first line as the quote. A run goes queued → running →
// succeeded in timed steps. The same question is not asked twice
// (`current`); rejected and accepted ranges are not suggested again.
import contract from "@fixtures/ipc-contract.json";
import { IpcError } from "./errors";
import { fixtureAssetId, type FixtureRecord } from "./fixture";
import type { FixtureShorts } from "./fixtureShorts";
import type { ChatModelDto, HighlightApiDto, HighlightCandidateDto, HighlightClient, HighlightRunDto, ItemHighlightsDto, JobDto, TranscriptClient, TranscriptSegmentDto } from "./types";

const err = (code: string, key: string) =>
  new IpcError(code, `fixture: ${key}`, { code, messageKey: `error.${code.toLowerCase()}`, retryable: false, suggestedAction: null, diagnosticId: key, safeDetails: {} });

const loopback = (u: URL) => ["localhost", "127.0.0.1", "[::1]"].includes(u.hostname);

interface Cand extends Omit<HighlightCandidateDto, "state"> {
  state: HighlightCandidateDto["state"] | "rejected";
  itemId: string;
  transcriptId: string;
  decided: boolean;
}

/** Do two ranges share more than half of the shorter one? */
const overlap = (a: [number, number], b: [number, number]) => {
  const shared = Math.min(a[1], b[1]) - Math.max(a[0], b[0]);
  return shared > 0 && shared * 2 > Math.min(a[1] - a[0], b[1] - b[0]);
};

/** The fixed rule's moments in `segs`. */
export function fixtureMoments(segs: TranscriptSegmentDto[]): { startMs: number; endMs: number; quote: string }[] {
  const out: { startMs: number; endMs: number; quote: string }[] = [];
  for (const k of [0, Math.floor(segs.length / 3), Math.floor((2 * segs.length) / 3)]) {
    const first = segs[k];
    if (!first) continue;
    let j = k;
    while (j + 1 < segs.length && segs[j]!.endMs - first.startMs < 20_000) j += 1;
    const end = segs[j]!.endMs;
    if (end - first.startMs < 5_000 || end - first.startMs > 180_000) continue;
    if (out.some((o) => overlap([o.startMs, o.endMs], [first.startMs, end]))) continue;
    out.push({ startMs: first.startMs, endMs: end, quote: first.text.split(/\s+/).slice(0, 5).join(" ") });
  }
  return out;
}

/** What the fixture's `/models` answers (OpenRouter-like). */
export const fixtureModels: ChatModelDto[] = [
  { id: "acme/tiny-chat", name: "Acme: Tiny Chat", contextLength: 8_000, structured: false },
  { id: "deepseek/deepseek-v4.1-flash", name: "DeepSeek: V4.1 Flash", contextLength: 163_840, structured: true },
  { id: "google/gemini-2.5-flash", name: "Google: Gemini 2.5 Flash", contextLength: 1_048_576, structured: true },
];

export function createFixtureHighlights(records: FixtureRecord[], transcripts: TranscriptClient, shorts: FixtureShorts, stepMs = 250): HighlightClient {
  let api: HighlightApiDto | null = null;
  const cands: Cand[] = [];
  const runs = new Map<string, HighlightRunDto>();
  const jobs = new Map<string, JobDto>();
  const answered = new Set<string>();
  const sample = contract.commands.list_highlights.response.job as JobDto;
  let clock = 1_795_000_000_000;
  let seq = 0;
  const now = () => (clock += 1000);
  const id = (base: number) => `00000000-0000-4000-8000-${String(base + ++seq).padStart(12, "0")}`;

  const settings = () => structuredClone({ api, pending: cands.filter((c) => !c.decided).length });
  const view = (itemId: string, extra: Partial<ItemHighlightsDto> = {}): ItemHighlightsDto =>
    structuredClone({
      candidates: cands
        .filter((c) => c.itemId === itemId && c.state !== "rejected")
        .sort((a, b) => Number(a.state === "accepted") - Number(b.state === "accepted") || a.rank - b.rank)
        .map((c): HighlightCandidateDto => ({ id: c.id, startMs: c.startMs, endMs: c.endMs, title: c.title, reason: c.reason, quote: c.quote, rank: c.rank, state: c.state === "accepted" ? "accepted" : "proposed", shortId: c.shortId })),
      lastRun: runs.get(itemId) ?? null,
      job: jobs.get(itemId) ?? null,
      outcome: null,
      shortId: null,
      ...extra,
    });

  const finish = async (itemId: string, transcriptId: string, fp: string) => {
    const job = jobs.get(itemId)!;
    if (job.status === "canceled") return;
    const segs = (await transcripts.getTranscript(transcriptId)).segments;
    const decided = cands.filter((c) => c.itemId === itemId && c.decided).map((c) => [c.startMs, c.endMs] as [number, number]);
    const found = fixtureMoments(segs).filter((m) => !decided.some((d) => overlap(d, [m.startMs, m.endMs])));
    for (let i = cands.length - 1; i >= 0; i--) if (cands[i]!.itemId === itemId && !cands[i]!.decided) cands.splice(i, 1);
    found.forEach((m, i) =>
      cands.push({ id: id(0xa100), itemId, transcriptId, startMs: m.startMs, endMs: m.endMs, title: `Moment ${i + 1}`, reason: "A complete thought with a clear start and end.", quote: m.quote, rank: i + 1, state: "proposed", shortId: null, decided: false }),
    );
    const sent = segs.reduce((n, s) => n + s.text.length + 20, 900);
    runs.set(itemId, { model: api?.model ?? "", url: api?.url ?? "", local: api?.local ?? true, errorCode: null, sentChars: sent, requests: 1, tokensIn: Math.round(sent / 4), tokensOut: 60 * found.length + 20, proposed: found.length, kept: found.length, createdAt: now() });
    jobs.set(itemId, { ...job, status: "succeeded", phase: "asking", unitsDone: 1, unitsTotal: 1, attempts: 1, canCancel: false, finishedAt: now(), updatedAt: clock });
    answered.add(fp);
  };

  return {
    async getHighlightApi() {
      return settings();
    },
    async setHighlightApi(url, model, key, allowRemote, privateRouting) {
      let u: URL;
      try {
        u = new URL(url.trim());
      } catch {
        throw err("INVALID_URL", "highlight-url-invalid");
      }
      if (!["http:", "https:"].includes(u.protocol)) throw err("INVALID_URL", "highlight-url-invalid");
      if (u.username || u.password) throw err("URL_HAS_CREDENTIALS", "highlight-url-credentials");
      if (!loopback(u) && !allowRemote) throw err("URL_BLOCKED", "highlight-api");
      if (!model.trim()) throw err("MODEL_MISSING", "highlight-api");
      if (key === "wrong") throw err("ACCESS_DENIED", "highlight-api");
      const hasKey = key === null ? (api?.hasKey ?? false) : key !== "";
      api = { url: u.toString().replace(/\/+$/, ""), model: model.trim(), hasKey, local: loopback(u), privateRouting, checkedAt: now() };
      return settings();
    },
    async listChatModels(url, key) {
      let u: URL;
      try {
        u = new URL(url.trim());
      } catch {
        throw err("INVALID_URL", "highlight-url-invalid");
      }
      if (key === "wrong") throw err("ACCESS_DENIED", "highlight-api");
      if (u.hostname.endsWith(".invalid")) throw err("NETWORK_UNAVAILABLE", "highlight-api");
      return structuredClone(fixtureModels);
    },
    async clearHighlightApi() {
      api = null;
      return settings();
    },
    async listHighlights(itemId) {
      return view(itemId);
    },
    async suggestHighlights(itemId, transcriptId, force) {
      if (!api) throw err("MODEL_MISSING", "highlight-no-api");
      const list = (await transcripts.listTranscripts(itemId)).transcripts;
      const t = list.find((x) => x.id === transcriptId && ["ready", "partial", "stale"].includes(x.status));
      if (!t || t.segmentCount === 0) throw err("FILE_MISSING", "highlight-no-transcript");
      const fp = JSON.stringify([api.url, api.model, api.privateRouting, transcriptId, t.updatedAt]);
      if (!force && answered.has(fp)) return view(itemId, { outcome: "current" });
      const open = jobs.get(itemId);
      if (open && (open.status === "queued" || open.status === "running")) return view(itemId, { outcome: "queued" });
      const r = records.find((x) => x.id === itemId);
      jobs.set(itemId, { ...sample, id: id(0xa300), itemId, itemTitle: r?.title ?? null, status: "queued", phase: null, unitsDone: 0, unitsTotal: 1, attempts: 0, canCancel: true, errorCode: null, createdAt: now(), updatedAt: clock, finishedAt: null });
      setTimeout(() => {
        const j = jobs.get(itemId);
        if (j) jobs.set(itemId, { ...j, status: "running", phase: "asking", updatedAt: now() });
        setTimeout(() => void finish(itemId, transcriptId, fp), stepMs);
      }, stepMs);
      return view(itemId, { outcome: "queued" });
    },
    async decideHighlight(cid, accept) {
      const c = cands.find((x) => x.id === cid);
      if (!c) throw err("FILE_MISSING", "highlight-not-found");
      if (c.decided) throw err("REVISION_CONFLICT", "highlight-decided");
      let shortId: string | null = null;
      if (accept) {
        const s = shorts.addAccepted(
          { itemId: c.itemId, assetId: fixtureAssetId(c.itemId), startMs: c.startMs, endMs: c.endMs, title: c.title, framing: "blur", position: null, captions: { transcriptId: c.transcriptId, style: "bold" } },
          c.reason,
        );
        shortId = s.id;
        c.state = "accepted";
        c.shortId = s.id;
      } else {
        c.state = "rejected";
      }
      c.decided = true;
      return view(c.itemId, { shortId });
    },
  };
}
