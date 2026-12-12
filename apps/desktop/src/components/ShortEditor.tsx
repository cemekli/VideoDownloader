import { useEffect, useRef, useState } from "react";
import { errorCode } from "../ipc/errors";
import { SHORT_MAX_MS, SHORT_MIN_MS, type BackendClient, type CaptionOverrides, type CaptionStyle, type PlaybackSource, type ShortDto, type ShortFraming } from "../ipc/types";
import { formatDuration } from "../format";
import { t } from "../i18n";
import { errorMessage } from "../labels";
import { Modal } from "./Modal";
import { CaptionSettings, TranscriptLines, captionAt, snapToLines, useTranscriptLines } from "./ShortCaptions";

/** What the editor opens on: a new clip from a library video, or a saved one. */
export type ShortTarget = { kind: "new"; itemId: string; title: string } | { kind: "edit"; short: ShortDto };

const FRAMINGS: ShortFraming[] = ["blur", "center", "manual", "original"];
/** The fine-adjust step (SHO-02). */
const NUDGE_MS = 500;
/** A new clip starts this long, or as long as the video. */
const DEFAULT_MS = 30_000;
/** Some sites take only shorts up to this long. */
const PLATFORM_HINT_MS = 60_000;

/** m:ss.s, so half-second steps show. */
export function clipTime(ms: number): string {
  const tenths = Math.floor((ms % 1000) / 100);
  return `${formatDuration(ms)}.${tenths}`;
}

/** Why a range can't be used, or null when it can (SHO-02). */
export function rangeProblem(startMs: number, endMs: number, durationMs: number | null): string | null {
  const len = endMs - startMs;
  if (durationMs !== null && endMs > durationMs) return t("shorts.editor.past_end");
  if (len < SHORT_MIN_MS) return t("shorts.editor.too_short", { min: formatDuration(SHORT_MIN_MS) });
  if (len > SHORT_MAX_MS) return t("shorts.editor.too_long", { max: formatDuration(SHORT_MAX_MS) });
  return null;
}

/**
 * Picks a clip's range in the video, its 9:16 framing and title (STATE.md
 * F9.2; SHO-01…03). Saving keeps a draft; "Save and make video" also
 * queues the file (`render_short`).
 */
export function ShortEditor({
  client,
  target,
  onClose,
  onSaved,
}: {
  client: BackendClient;
  target: ShortTarget;
  onClose: () => void;
  /** After a save; `made` when the file was queued too. */
  onSaved: (short: ShortDto, made: boolean) => void;
}) {
  const editing = target.kind === "edit" ? target.short : null;
  const itemId = target.kind === "new" ? target.itemId : (target.short.sourceItemId ?? "");
  const [source, setSource] = useState<PlaybackSource | null | undefined>(undefined);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [durationMs, setDurationMs] = useState<number | null>(null);
  const [startMs, setStartMs] = useState(editing?.startMs ?? 0);
  const [endMs, setEndMs] = useState(editing?.endMs ?? DEFAULT_MS);
  const [title, setTitle] = useState(editing?.title ?? (target.kind === "new" ? target.title : ""));
  const [description, setDescription] = useState(editing?.description ?? "");
  const [framing, setFraming] = useState<ShortFraming>(editing?.framing ?? "blur");
  const [position, setPosition] = useState(editing?.position ?? 500);
  const [busy, setBusy] = useState(false);
  const [saveError, setSaveError] = useState<string | null>(null);
  // Captions and transcript lines (F9.3).
  const [captionsOn, setCaptionsOn] = useState(!!editing?.captions);
  const [wantedTranscript, setWantedTranscript] = useState<string | null>(editing?.captions?.transcriptId ?? null);
  const [style, setStyle] = useState<CaptionStyle>(editing?.captions?.style ?? "bold");
  const [overrides, setOverrides] = useState<CaptionOverrides>(editing?.captionOverrides ?? {});
  const [nowMsState, setNowMs] = useState(editing?.startMs ?? 0);
  const [lines, transcriptId] = useTranscriptLines(client, itemId, wantedTranscript);
  const segments = lines.status === "ready" ? lines.segments : [];
  const video = useRef<HTMLVideoElement>(null);
  const previewing = useRef(false);

  useEffect(() => {
    let live = true;
    client
      .getPlayback(itemId)
      .then((p) => {
        if (!live) return;
        const s = p.sources.find((x) => x.mediaKind === "video" && x.available) ?? p.sources.find((x) => x.mediaKind === "video") ?? null;
        setSource(s);
        if (s?.durationMs) {
          setDurationMs(s.durationMs);
          // A new clip fits in the video.
          if (!editing) setEndMs((e) => Math.min(e, s.durationMs!));
        }
      })
      .catch((e) => live && setLoadError(errorMessage(errorCode(e))));
    return () => {
      live = false;
    };
  }, [client, itemId, editing]);

  const nowMs = () => Math.round((video.current?.currentTime ?? 0) * 1000);
  const seek = (ms: number) => {
    const v = video.current;
    if (v) v.currentTime = ms / 1000;
  };
  const clamp = (ms: number) => Math.max(0, durationMs === null ? ms : Math.min(ms, durationMs));
  const setStart = (ms: number) => {
    setStartMs(clamp(ms));
    seek(clamp(ms));
  };
  const setEnd = (ms: number) => {
    setEndMs(clamp(ms));
    seek(clamp(ms));
  };
  const preview = () => {
    const v = video.current;
    if (!v) return;
    previewing.current = true;
    v.currentTime = startMs / 1000;
    void Promise.resolve(v.play()).catch(() => {});
  };

  const snap = () => {
    const [a, b] = snapToLines(startMs, endMs, segments);
    setStartMs(clamp(a));
    setEndMs(clamp(b));
    seek(clamp(a));
  };
  const chooseTranscript = (id: string) => {
    // Corrections belong to the lines of one transcript.
    setOverrides({});
    setWantedTranscript(id);
  };
  const override = (id: string, text: string | null) =>
    setOverrides((o) => {
      const n = { ...o };
      if (text === null) delete n[id];
      else n[id] = text;
      return n;
    });
  const captions = captionsOn && transcriptId ? { transcriptId, style } : null;
  const caption = captions ? captionAt(nowMsState, segments, overrides) : null;

  const problem = rangeProblem(startMs, endMs, durationMs);
  const len = endMs - startMs;
  const titleOk = title.trim().length > 0;

  const save = async (make: boolean) => {
    setBusy(true);
    setSaveError(null);
    try {
      const pos = framing === "manual" ? position : null;
      let s: ShortDto;
      if (editing) {
        s = await client.updateShort({ id: editing.id, startMs, endMs, title, description, framing, position: pos, captions, captionOverrides: overrides });
      } else {
        s = await client.createShort({ itemId, assetId: source!.assetId, startMs, endMs, title, framing, position: pos, captions });
        // A new clip's corrections go with a first edit.
        if (captions && Object.keys(overrides).length > 0)
          s = await client.updateShort({ id: s.id, startMs, endMs, title, description: null, framing, position: pos, captions, captionOverrides: overrides });
      }
      if (make) s = await client.renderShort(s.id);
      onSaved(s, make);
    } catch (e) {
      const code = errorCode(e);
      setSaveError(code === "REVISION_CONFLICT" ? t("shorts.editor.busy") : code === "INPUT_REJECTED" ? t("shorts.editor.bad_range") : errorMessage(code));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Modal title={t(editing ? "shorts.editor.edit" : "shorts.editor.new")} onClose={onClose} testId="short-editor" wide className="modal-player">
      {loadError && (
        <p className="warning" role="alert">
          {loadError}
        </p>
      )}
      {source === null && (
        <p className="warning" data-testid="short-no-video">
          {t("shorts.editor.no_video")}
        </p>
      )}
      {source && !source.available && (
        <p className="warning" data-testid="short-unavailable">
          {t("shorts.editor.unavailable")}
        </p>
      )}
      {source?.available && (
        <div className={`short-editor${segments.length ? " with-lines" : ""}`}>
          <div className="short-editor-main">
            <div className="short-stage">
              <video
                ref={video}
                className="player-video short-editor-video"
                src={source.url}
                controls
                preload="metadata"
                tabIndex={0}
                aria-label={title}
                data-testid="short-video"
                onLoadedMetadata={(e) => {
                  const d = e.currentTarget.duration;
                  if (Number.isFinite(d) && d > 0) {
                    const ms = Math.round(d * 1000);
                    setDurationMs(ms);
                    if (!editing) setEndMs((x) => Math.min(x, ms));
                  }
                  e.currentTarget.currentTime = startMs / 1000;
                }}
                onTimeUpdate={(e) => {
                  setNowMs(Math.round(e.currentTarget.currentTime * 1000));
                  // "Preview the range" stops at the end.
                  if (previewing.current && e.currentTarget.currentTime * 1000 >= endMs) {
                    previewing.current = false;
                    e.currentTarget.pause();
                  }
                }}
                onPause={() => (previewing.current = false)}
                onSeeked={(e) => setNowMs(Math.round(e.currentTarget.currentTime * 1000))}
              />
              {caption && (
                <div className={`caption-preview caption-${style}`} aria-hidden="true" data-testid="short-caption-preview">
                  <span>{caption}</span>
                </div>
              )}
            </div>
            <div className="short-range" role="group" aria-label={t("shorts.editor.length", { length: clipTime(Math.max(0, len)) })}>
              {(
                [
                  ["start", startMs, setStart, "shorts.editor.set_start"],
                  ["end", endMs, setEnd, "shorts.editor.set_end"],
                ] as const
              ).map(([which, ms, set, setLabel]) => (
                <div key={which} className="short-range-row">
                  <span className="short-range-label">{t(which === "start" ? "shorts.editor.start" : "shorts.editor.end")}</span>
                  <button
                    type="button"
                    className="button button-quiet"
                    onClick={() => set(ms - NUDGE_MS)}
                    aria-label={`−0.5 s (${t(which === "start" ? "shorts.editor.start" : "shorts.editor.end")})`}
                    title={t("shorts.editor.earlier")}
                    data-testid={`short-${which}-earlier`}
                  >
                    −0.5 s
                  </button>
                  <strong className="short-time" data-testid={`short-${which}`} data-ms={ms}>
                    {clipTime(ms)}
                  </strong>
                  <button
                    type="button"
                    className="button button-quiet"
                    onClick={() => set(ms + NUDGE_MS)}
                    aria-label={`+0.5 s (${t(which === "start" ? "shorts.editor.start" : "shorts.editor.end")})`}
                    title={t("shorts.editor.later")}
                    data-testid={`short-${which}-later`}
                  >
                    +0.5 s
                  </button>
                  <button type="button" className="button" onClick={() => set(nowMs())} data-testid={`short-set-${which}`}>
                    {t(setLabel)}
                  </button>
                </div>
              ))}
              <p className="small" aria-live="polite">
                <span data-testid="short-length">{t("shorts.editor.length", { length: clipTime(Math.max(0, len)) })}</span>
                {problem ? (
                  <span className="field-error" role="alert" data-testid="short-range-problem">
                    {" "}
                    {problem}
                  </span>
                ) : (
                  len > PLATFORM_HINT_MS && <span className="muted"> {t("shorts.editor.long_hint")}</span>
                )}
              </p>
              <button type="button" className="button" disabled={!!problem} onClick={preview} data-testid="short-preview">
                ▶ {t("shorts.editor.preview")}
              </button>
              {segments.length > 0 && (
                <button type="button" className="button button-quiet" onClick={snap} data-testid="short-snap">
                  {t("shorts.lines.snap")}
                </button>
              )}
            </div>
            <div className="short-form">
              <label className="field">
                <span>{t("shorts.editor.title_label")}</span>
                <input type="text" value={title} maxLength={200} onChange={(e) => setTitle(e.target.value)} aria-invalid={!titleOk} data-testid="short-title" />
              </label>
              {editing && (
                <label className="field">
                  <span>{t("shorts.editor.description_label")}</span>
                  <textarea value={description} maxLength={2000} rows={3} onChange={(e) => setDescription(e.target.value)} data-testid="short-description" />
                </label>
              )}
              <label className="field">
                <span>{t("shorts.editor.framing")}</span>
                <select value={framing} onChange={(e) => setFraming(e.target.value as ShortFraming)} data-testid="short-framing">
                  {FRAMINGS.map((f) => (
                    <option key={f} value={f}>
                      {t(`shorts.framing.${f}`)}
                    </option>
                  ))}
                </select>
              </label>
              {framing === "manual" && (
                <label className="field">
                  <span>{t("shorts.editor.position")}</span>
                  <span className="short-position">
                    <span className="muted small">{t("shorts.editor.position_left")}</span>
                    <input type="range" min={0} max={1000} step={10} value={position} onChange={(e) => setPosition(Number(e.target.value))} data-testid="short-position" />
                    <span className="muted small">{t("shorts.editor.position_right")}</span>
                  </span>
                </label>
              )}
              <CaptionSettings
                state={lines}
                transcriptId={transcriptId}
                on={captionsOn}
                style={style}
                overrides={overrides}
                startMs={startMs}
                endMs={endMs}
                onOn={setCaptionsOn}
                onTranscript={chooseTranscript}
                onStyle={setStyle}
                onOverride={override}
              />
            </div>
          </div>
          {segments.length > 0 && (
            <aside className="short-lines-panel" aria-label={t("shorts.lines.title")}>
              <h3>{t("shorts.lines.title")}</h3>
              <p className="muted small">{t("shorts.lines.hint")}</p>
              <TranscriptLines segments={segments} startMs={startMs} endMs={endMs} nowMs={nowMsState} onSeek={seek} onStart={(ms) => setStart(ms)} onEnd={(ms) => setEnd(ms)} />
            </aside>
          )}
        </div>
      )}
      {saveError && (
        <p className="field-error" role="alert" data-testid="short-save-error">
          {saveError}
        </p>
      )}
      <div className="modal-actions">
        <button type="button" className="button" onClick={onClose} data-testid="short-close">
          {t("common.close")}
        </button>
        {source?.available && (
          <>
            <button type="button" className="button" disabled={busy || !!problem || !titleOk} onClick={() => void save(false)} data-testid="short-save">
              {t("shorts.editor.save")}
            </button>
            <button type="button" className="button button-primary" disabled={busy || !!problem || !titleOk} onClick={() => void save(true)} data-testid="short-save-make">
              {t("shorts.editor.save_make")}
            </button>
          </>
        )}
      </div>
    </Modal>
  );
}
