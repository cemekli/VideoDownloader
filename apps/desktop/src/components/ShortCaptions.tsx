import { useEffect, useState } from "react";
import { errorCode } from "../ipc/errors";
import type { CaptionOverrides, CaptionStyle, TranscriptClient, TranscriptDto, TranscriptSegmentDto } from "../ipc/types";
import { formatDuration } from "../format";
import { t } from "../i18n";
import { errorMessage } from "../labels";
import { languageName, sourceLabel } from "./Transcripts";

export const CAPTION_STYLES: CaptionStyle[] = ["bold", "box", "yellow"];
/** Longest corrected caption line (the backend's limit). */
export const MAX_CAPTION_TEXT = 500;

/** A transcript usable for choosing a range and for captions: it has lines. */
const usable = (tr: TranscriptDto) => (tr.status === "ready" || tr.status === "partial" || tr.status === "stale") && tr.segmentCount > 0;

export type TranscriptState = { status: "loading" } | { status: "error"; message: string } | { status: "ready"; transcripts: TranscriptDto[]; segments: TranscriptSegmentDto[] };

/**
 * The item's transcripts and the lines of the chosen one (F9.3, SHO-04,
 * SHO-08). `wanted` is the transcript to show; null picks the first usable.
 */
export function useTranscriptLines(client: TranscriptClient, itemId: string, wanted: string | null): [TranscriptState, string | null] {
  const [state, setState] = useState<TranscriptState>({ status: "loading" });
  const [chosen, setChosen] = useState<string | null>(null);
  useEffect(() => {
    let live = true;
    (async () => {
      try {
        const list = (await client.listTranscripts(itemId)).transcripts.filter(usable);
        const pick = list.find((x) => x.id === wanted) ?? list[0] ?? null;
        const segments = pick ? (await client.getTranscript(pick.id)).segments : [];
        if (!live) return;
        setChosen(pick?.id ?? null);
        setState({ status: "ready", transcripts: list, segments });
      } catch (e) {
        if (live) setState({ status: "error", message: errorMessage(errorCode(e)) });
      }
    })();
    return () => {
      live = false;
    };
  }, [client, itemId, wanted]);
  return [state, chosen];
}

/** The range moved to the nearest line start and line end (SHO-04). */
export function snapToLines(startMs: number, endMs: number, segments: TranscriptSegmentDto[]): [number, number] {
  if (segments.length === 0) return [startMs, endMs];
  const nearest = (ms: number, edges: number[]) => (edges.length ? edges.reduce((a, b) => (Math.abs(b - ms) < Math.abs(a - ms) ? b : a)) : ms);
  const s = nearest(
    startMs,
    segments.map((x) => x.startMs),
  );
  const e = nearest(
    endMs,
    segments.map((x) => x.endMs).filter((x) => x > s),
  );
  return [s, e];
}

/** The caption shown at `ms`: the corrected text if there is one; "" hides it. */
export function captionAt(ms: number, segments: TranscriptSegmentDto[], overrides: CaptionOverrides): string | null {
  const seg = segments.find((x) => x.startMs <= ms && ms < x.endMs);
  if (!seg) return null;
  const text = (overrides[seg.id] ?? seg.text).trim();
  return text || null;
}

/** A transcript's name in a list: language and where it came from. */
export function transcriptName(tr: TranscriptDto): string {
  return `${languageName(tr.language)} · ${sourceLabel(tr)}`;
}

/**
 * The transcript's lines; each can be played, or used as the clip's start
 * or end (SHO-04). Lines inside the range are marked.
 */
export function TranscriptLines({
  segments,
  startMs,
  endMs,
  nowMs,
  onSeek,
  onStart,
  onEnd,
}: {
  segments: TranscriptSegmentDto[];
  startMs: number;
  endMs: number;
  nowMs: number;
  onSeek: (ms: number) => void;
  onStart: (ms: number) => void;
  onEnd: (ms: number) => void;
}) {
  return (
    <ol className="short-lines" aria-label={t("shorts.lines.title")} data-testid="short-lines">
      {segments.map((s) => {
        const inside = s.endMs > startMs && s.startMs < endMs;
        const current = s.startMs <= nowMs && nowMs < s.endMs;
        return (
          <li key={s.id} className={`short-line${inside ? " inside" : ""}${current ? " current" : ""}`} data-testid="short-line" data-inside={inside ? "true" : undefined} data-start-ms={s.startMs}>
            <button type="button" className="link-button short-line-time" data-testid="short-line-seek" onClick={() => onSeek(s.startMs)} aria-label={t("shorts.lines.play", { time: formatDuration(s.startMs) })}>
              {formatDuration(s.startMs)}
            </button>
            <span className="short-line-text">{s.text}</span>
            <span className="short-line-actions">
              <button
                type="button"
                className="button button-quiet button-small"
                onClick={() => onStart(s.startMs)}
                aria-label={t("shorts.lines.start_at", { time: formatDuration(s.startMs) })}
                data-testid="short-line-start"
              >
                {t("shorts.lines.start")}
              </button>
              <button
                type="button"
                className="button button-quiet button-small"
                onClick={() => onEnd(s.endMs)}
                aria-label={t("shorts.lines.end_at", { time: formatDuration(s.endMs) })}
                data-testid="short-line-end"
              >
                {t("shorts.lines.end")}
              </button>
            </span>
          </li>
        );
      })}
    </ol>
  );
}

/**
 * Captions for the clip (SHO-08): on or off, which transcript, the look,
 * and the text of each line in the range, which can be corrected (the
 * transcript itself does not change) or emptied to hide the line.
 */
export function CaptionSettings({
  state,
  transcriptId,
  on,
  style,
  overrides,
  startMs,
  endMs,
  onOn,
  onTranscript,
  onStyle,
  onOverride,
}: {
  state: TranscriptState;
  transcriptId: string | null;
  on: boolean;
  style: CaptionStyle;
  overrides: CaptionOverrides;
  startMs: number;
  endMs: number;
  onOn: (on: boolean) => void;
  onTranscript: (id: string) => void;
  onStyle: (s: CaptionStyle) => void;
  onOverride: (segmentId: string, text: string | null) => void;
}) {
  if (state.status === "loading") return <p className="muted small">{t("shorts.loading")}</p>;
  if (state.status === "error") return <p className="warning small">{state.message}</p>;
  if (state.transcripts.length === 0)
    return (
      <p className="muted small" data-testid="short-no-transcript">
        {t("shorts.captions.no_transcript")}
      </p>
    );
  const inRange = state.segments.filter((s) => s.endMs > startMs && s.startMs < endMs);
  return (
    <fieldset className="short-captions" data-testid="short-captions">
      <legend>{t("shorts.captions.title")}</legend>
      <label className="choice">
        <input type="checkbox" checked={on} onChange={(e) => onOn(e.target.checked)} data-testid="short-captions-on" />
        {t("shorts.captions.burn_in")}
      </label>
      {on && (
        <>
          {state.transcripts.length > 1 && (
            <label className="field">
              <span>{t("shorts.captions.transcript")}</span>
              <select value={transcriptId ?? ""} onChange={(e) => onTranscript(e.target.value)} data-testid="short-captions-transcript">
                {state.transcripts.map((tr) => (
                  <option key={tr.id} value={tr.id}>
                    {transcriptName(tr)}
                  </option>
                ))}
              </select>
            </label>
          )}
          <label className="field">
            <span>{t("shorts.captions.style")}</span>
            <select value={style} onChange={(e) => onStyle(e.target.value as CaptionStyle)} data-testid="short-captions-style">
              {CAPTION_STYLES.map((s) => (
                <option key={s} value={s}>
                  {t(`shorts.captions.style.${s}`)}
                </option>
              ))}
            </select>
          </label>
          <p className="muted small">{t("shorts.captions.edit_hint")}</p>
          {inRange.length === 0 ? (
            <p className="muted small" data-testid="short-captions-none">
              {t("shorts.captions.none_in_range")}
            </p>
          ) : (
            <ol className="short-caption-lines" data-testid="short-caption-lines">
              {inRange.map((s) => {
                const changed = s.id in overrides;
                return (
                  <li key={s.id} className="short-caption-line" data-testid="short-caption-line" data-changed={changed ? "true" : undefined}>
                    <span className="muted small short-line-time">{formatDuration(s.startMs)}</span>
                    <input
                      type="text"
                      value={overrides[s.id] ?? s.text}
                      maxLength={MAX_CAPTION_TEXT}
                      onChange={(e) => onOverride(s.id, e.target.value === s.text ? null : e.target.value)}
                      aria-label={t("shorts.captions.line", { time: formatDuration(s.startMs) })}
                      data-testid="short-caption-text"
                    />
                    {changed && (
                      <button type="button" className="link-button small" onClick={() => onOverride(s.id, null)} data-testid="short-caption-reset">
                        {t("shorts.captions.reset")}
                      </button>
                    )}
                  </li>
                );
              })}
            </ol>
          )}
        </>
      )}
    </fieldset>
  );
}
