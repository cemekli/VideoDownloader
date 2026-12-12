// Fixture short clips (STATE.md F9.2, ADR-0041). Same shapes and errors as
// the backend (`shorts_commands.rs`). "Make" goes queued → rendering in
// timed steps and ends ready; the made file plays from the playback matrix
// like a library video. A clip from a removed source keeps its file.
import contract from "@fixtures/ipc-contract.json";
import { IpcError } from "./errors";
import { fixtureAssetId, type FixtureRecord } from "./fixture";
import { FIXTURE_MEDIA_PATH } from "./fixtureData";
import { SHORT_MAX_MS, SHORT_MIN_MS, type JobDto, type NewShortArgs, type ShortClient, type ShortDto, type ShortEditArgs, type ShortFraming, type ShortCaptions, type CaptionOverrides } from "./types";

const err = (code: string, key: string) =>
  new IpcError(code, `fixture: ${key}`, { code, messageKey: `error.${code.toLowerCase()}`, retryable: false, suggestedAction: null, diagnosticId: key, safeDetails: {} });

interface Clip {
  id: string;
  title: string;
  description: string | null;
  itemId: string;
  assetId: string;
  startMs: number;
  endMs: number;
  framing: ShortFraming;
  position: number | null;
  captions: ShortCaptions | null;
  overrides: CaptionOverrides;
  status: ShortDto["status"];
  renderedKey: string | null;
  sizeBytes: number | null;
  createdAt: number;
  updatedAt: number;
  renderedAt: number | null;
  job: JobDto | null;
  origin: ShortDto["origin"];
}

const keyOf = (c: Clip) => JSON.stringify([c.startMs, c.endMs, c.framing, c.position, c.captions, c.captions ? c.overrides : null]);
const busy = (c: Clip) => c.status === "queued" || c.status === "rendering";

/** Shorts plus the draft an accepted highlight makes (F9.4). */
export type FixtureShorts = ShortClient & {
  addAccepted(a: NewShortArgs, description: string): ShortDto;
};

export function createFixtureShorts(records: FixtureRecord[], stepMs = 250): FixtureShorts {
  const clips: Clip[] = [];
  const sample = contract.commands.render_short.response.job as JobDto;
  const timers = new Map<string, ReturnType<typeof setTimeout>>();
  let clock = 1_794_000_000_000;
  let seq = 0;
  const now = () => (clock += 1000);

  const find = (id: string) => {
    const c = clips.find((x) => x.id === id);
    if (!c) throw err("FILE_MISSING", "short-not-found");
    return c;
  };
  const record = (id: string) => records.find((r) => r.id === id && !r.removed) ?? null;
  const settle = (c: Clip) => (c.renderedKey === null ? "draft" : c.renderedKey === keyOf(c) ? "ready" : "stale");
  const dto = (c: Clip): ShortDto =>
    structuredClone({
      id: c.id,
      title: c.title,
      description: c.description,
      sourceItemId: record(c.itemId) ? c.itemId : null,
      sourceTitle: record(c.itemId)?.title ?? null,
      startMs: c.startMs,
      endMs: c.endMs,
      framing: c.framing,
      position: c.position,
      captions: c.captions,
      captionOverrides: c.overrides,
      origin: c.origin,
      status: c.status,
      errorCode: null,
      sizeBytes: c.renderedKey ? c.sizeBytes : null,
      url: c.renderedKey ? `${FIXTURE_MEDIA_PATH}mp4-h264-aac.mp4` : null,
      createdAt: c.createdAt,
      updatedAt: c.updatedAt,
      renderedAt: c.renderedAt,
      job: c.job,
    });
  const range = (startMs: number, endMs: number, durationMs: number | null) => {
    const len = endMs - startMs;
    if (startMs < 0 || len < SHORT_MIN_MS || len > SHORT_MAX_MS || (durationMs !== null && endMs > durationMs)) throw err("INPUT_REJECTED", "short-bad-range");
  };
  const text = (title: string) => {
    const t = title.trim();
    if (!t || t.length > 200) throw err("INPUT_REJECTED", "short-bad-title");
    return t;
  };
  const position = (framing: ShortFraming, p: number | null) => (framing === "manual" ? Math.max(0, Math.min(1000, Math.round(p ?? 500))) : null);

  const step = (c: Clip) => {
    const job = c.job!;
    const total = c.endMs - c.startMs;
    const done = Math.min(total, (job.unitsDone ?? 0) + Math.ceil(total / 4));
    if (done >= total) {
      c.job = { ...job, status: "succeeded", phase: "encode", unitsDone: total, unitsTotal: total, attempts: 1, canCancel: false, finishedAt: now(), updatedAt: clock };
      c.renderedKey = keyOf(c);
      c.sizeBytes = Math.round(total * 1000);
      c.renderedAt = clock;
      c.status = "ready";
      timers.delete(c.id);
      return;
    }
    c.status = "rendering";
    c.job = { ...job, status: "running", phase: "encode", unitsDone: done, unitsTotal: total, attempts: 1, updatedAt: now() };
    timers.set(
      c.id,
      setTimeout(() => step(c), stepMs),
    );
  };

  const list = async () => ({ shorts: [...clips].sort((a, b) => b.createdAt - a.createdAt).map(dto) });

  const add = (a: NewShortArgs, origin: ShortDto["origin"], description: string | null) => {
    const r = record(a.itemId);
    if (!r || !r.fileName || r.localState !== "local_ready" || a.assetId !== fixtureAssetId(r.id)) throw err("FILE_MISSING", "short-no-video");
    range(a.startMs, a.endMs, r.durationMs);
    seq += 1;
    const c: Clip = {
      id: `00000000-0000-4000-8000-${String(0xf100 + seq).padStart(12, "0")}`,
      title: text(a.title),
      description,
      itemId: r.id,
      assetId: a.assetId,
      startMs: a.startMs,
      endMs: a.endMs,
      framing: a.framing,
      position: position(a.framing, a.position),
      captions: a.captions,
      overrides: {},
      status: "draft",
      renderedKey: null,
      sizeBytes: null,
      createdAt: now(),
      updatedAt: clock,
      renderedAt: null,
      job: null,
      origin,
    };
    clips.push(c);
    return dto(c);
  };

  return {
    listShorts: list,
    addAccepted: (a, description) => add(a, "ai_accepted", description || null),
    async createShort(a: NewShortArgs) {
      return add(a, "manual", null);
    },
    async updateShort(e: ShortEditArgs) {
      const c = find(e.id);
      if (busy(c)) throw err("REVISION_CONFLICT", "short-busy");
      const r = record(c.itemId);
      range(e.startMs, e.endMs, r?.durationMs ?? null);
      c.title = text(e.title);
      if (e.description !== null) c.description = e.description.trim() || null;
      c.startMs = e.startMs;
      c.endMs = e.endMs;
      c.framing = e.framing;
      c.position = position(e.framing, e.position);
      c.captions = e.captions;
      if (e.captionOverrides !== null) {
        if (Object.values(e.captionOverrides).some((v) => v.length > 500)) throw err("INPUT_REJECTED", "short-bad-title");
        c.overrides = Object.fromEntries(Object.entries(e.captionOverrides).map(([k, v]) => [k, v.split(/\s+/).filter(Boolean).join(" ")]));
      }
      c.updatedAt = now();
      c.status = settle(c);
      return dto(c);
    },
    async renderShort(id) {
      const c = find(id);
      if (busy(c)) return dto(c);
      if (!record(c.itemId)) throw err("FILE_MISSING", "short-no-video");
      seq += 1;
      c.job = { ...sample, id: `00000000-0000-4000-8000-${String(0xf200 + seq).padStart(12, "0")}`, itemId: c.itemId, itemTitle: record(c.itemId)?.title ?? null, status: "queued", unitsDone: null, unitsTotal: null, attempts: 0, canCancel: true, createdAt: now(), updatedAt: clock, finishedAt: null };
      c.status = "queued";
      timers.set(
        c.id,
        setTimeout(() => step(c), stepMs),
      );
      return dto(c);
    },
    async cancelShort(id) {
      const c = find(id);
      clearTimeout(timers.get(id));
      timers.delete(id);
      if (c.job && busy(c)) c.job = { ...c.job, status: "canceled", canCancel: false, finishedAt: now(), updatedAt: clock };
      c.status = settle(c);
      return dto(c);
    },
    async deleteShort(id) {
      find(id);
      clearTimeout(timers.get(id));
      timers.delete(id);
      clips.splice(
        clips.findIndex((x) => x.id === id),
        1,
      );
      return list();
    },
    async revealShort(id) {
      if (!find(id).renderedKey) throw err("FILE_MISSING", "short-no-file");
    },
  };
}
