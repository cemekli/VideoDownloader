import { useCallback, useEffect, useState } from "react";
import { errorCode } from "../ipc/errors";
import type { BackendClient, ShortDto } from "../ipc/types";
import { formatBytes, formatDuration } from "../format";
import { t } from "../i18n";
import { errorMessage } from "../labels";
import { ConfirmDialog } from "./Dialogs";
import { Modal } from "./Modal";
import { ShortEditor, type ShortTarget } from "./ShortEditor";

/** How often the list is read again while a clip is being made. */
export const SHORTS_POLL_MS = 1_000;

type State = { status: "loading" } | { status: "error"; code: string } | { status: "ready"; shorts: ShortDto[] };

const busy = (s: ShortDto) => s.status === "queued" || s.status === "rendering";

function Progress({ s }: { s: ShortDto }) {
  const done = s.job?.unitsDone ?? null;
  const total = s.job?.unitsTotal ?? null;
  const known = done !== null && total !== null && total > 0;
  const pct = known ? Math.min(100, Math.round((done / total) * 100)) : null;
  const text = known ? `${pct}% · ${t("shorts.progress", { done: formatDuration(done), total: formatDuration(total) })}` : t(`shorts.status.${s.status}`);
  return (
    <div className="job-progress">
      <div
        className={`bar${known ? "" : " bar-indeterminate"}`}
        role="progressbar"
        aria-label={s.title}
        aria-valuemin={known ? 0 : undefined}
        aria-valuemax={known ? 100 : undefined}
        aria-valuenow={pct ?? undefined}
        aria-valuetext={text}
        data-testid="short-progress"
      >
        <span style={known ? { width: `${pct}%` } : undefined} />
      </div>
      <span className="muted small">{text}</span>
    </div>
  );
}

/**
 * The Shorts screen (STATE.md F9.2; SHO-01, 07, 09, 12): every clip with
 * its source, range and state; make, stop, play, show in folder, edit and
 * delete. Clips are started from an item's details ("Make a short").
 */
export function ShortsView({ client, notify }: { client: BackendClient; notify: (text: string, tone?: "info" | "error") => void }) {
  const [state, setState] = useState<State>({ status: "loading" });
  const [editor, setEditor] = useState<ShortTarget | null>(null);
  const [deleting, setDeleting] = useState<ShortDto | null>(null);
  const [playing, setPlaying] = useState<ShortDto | null>(null);
  const [working, setWorking] = useState<string | null>(null);

  const load = useCallback(async () => {
    try {
      const r = await client.listShorts();
      setState({ status: "ready", shorts: r.shorts });
    } catch (e) {
      setState({ status: "error", code: errorCode(e) });
    }
  }, [client]);

  useEffect(() => {
    let live = true;
    let unlisten: (() => void) | null = null;
    void load();
    client.onJobChanged(() => live && void load()).then(
      (u) => (live ? (unlisten = u) : u()),
      () => {},
    );
    return () => {
      live = false;
      unlisten?.();
    };
  }, [client, load]);

  // Progress also comes from reading the list while something is being made.
  const anyBusy = state.status === "ready" && state.shorts.some(busy);
  useEffect(() => {
    if (!anyBusy) return;
    const id = setInterval(() => void load(), SHORTS_POLL_MS);
    return () => clearInterval(id);
  }, [anyBusy, load]);

  const act = async (s: ShortDto, what: "make" | "cancel" | "reveal") => {
    setWorking(s.id);
    try {
      if (what === "make") {
        await client.renderShort(s.id);
        notify(t("shorts.queued", { title: s.title }));
      } else if (what === "cancel") {
        await client.cancelShort(s.id);
        notify(t("shorts.stopped", { title: s.title }));
      } else await client.revealShort(s.id);
      await load();
    } catch (e) {
      notify(errorMessage(errorCode(e)), "error");
    } finally {
      setWorking(null);
    }
  };

  const list = state.status === "ready" ? state.shorts : [];
  return (
    <div className="downloads shorts" data-testid="shorts">
      <p className="muted small" data-testid="shorts-legal">
        {t("shorts.legal")}
      </p>
      {state.status === "loading" && <p role="status">{t("shorts.loading")}</p>}
      {state.status === "error" && <p role="alert">{errorMessage(state.code)}</p>}
      {state.status === "ready" && list.length === 0 && (
        <div className="results-state" data-testid="shorts-empty">
          <h2>{t("shorts.empty.title")}</h2>
          <p>{t("shorts.empty.body")}</p>
        </div>
      )}
      {list.length > 0 && (
        <ul className="job-list" data-testid="short-list">
          {list.map((s) => {
            const disabled = working === s.id;
            const length = s.endMs - s.startMs;
            return (
              <li key={s.id} className="job short" data-testid="short-row" data-status={s.status} data-short-id={s.id}>
                <div className="job-head">
                  <strong className="job-title">{s.title}</strong>
                  <span className={`job-status job-status-${s.status === "ready" ? "succeeded" : s.status}`} data-testid="short-status">
                    {t(`shorts.status.${s.status}`)}
                  </span>
                </div>
                <p className="muted small">
                  {s.sourceTitle ? t("shorts.from", { title: s.sourceTitle }) : <span data-testid="short-source-gone">{t("shorts.source_gone")}</span>}
                </p>
                <p className="muted small">
                  <span data-testid="short-range">{t("shorts.range", { start: formatDuration(s.startMs), end: formatDuration(s.endMs), length: formatDuration(length) })}</span>
                  {" · "}
                  {t(`shorts.framing.${s.framing}`)}
                  {s.captions && <span data-testid="short-has-captions">{` · ${t("shorts.captions.on")}`}</span>}
                  {s.sizeBytes !== null && ` · ${formatBytes(s.sizeBytes)}`}
                </p>
                {s.description && <p className="small">{s.description}</p>}
                {busy(s) && <Progress s={s} />}
                {s.status === "failed" && s.errorCode && (
                  <p className="job-error small" role="alert" data-testid="short-error">
                    {errorMessage(s.errorCode)}
                  </p>
                )}
                {s.status === "stale" && <p className="muted small">{t("shorts.stale_hint")}</p>}
                <div className="actions">
                  {s.url && (
                    <button type="button" className="button button-primary" disabled={disabled} onClick={() => setPlaying(s)} data-testid="short-play">
                      ▶ {t("shorts.play")}
                    </button>
                  )}
                  {busy(s) ? (
                    <button type="button" className="button" disabled={disabled} onClick={() => void act(s, "cancel")} data-testid="short-cancel">
                      {t("shorts.cancel")}
                    </button>
                  ) : (
                    s.status !== "ready" &&
                    s.sourceItemId && (
                      <button type="button" className={`button${s.url ? "" : " button-primary"}`} disabled={disabled} onClick={() => void act(s, "make")} data-testid="short-make">
                        {t(s.status === "draft" ? "shorts.make" : "shorts.make_again")}
                      </button>
                    )
                  )}
                  {s.url && (
                    <button type="button" className="button" disabled={disabled} onClick={() => void act(s, "reveal")} data-testid="short-reveal">
                      {t("shorts.reveal")}
                    </button>
                  )}
                  {s.sourceItemId && !busy(s) && (
                    <button type="button" className="button button-quiet" disabled={disabled} onClick={() => setEditor({ kind: "edit", short: s })} data-testid="short-edit">
                      {t("shorts.edit")}
                    </button>
                  )}
                  <button type="button" className="button button-quiet" disabled={disabled} onClick={() => setDeleting(s)} data-testid="short-delete">
                    {t("shorts.delete")}
                  </button>
                </div>
              </li>
            );
          })}
        </ul>
      )}
      {editor && (
        <ShortEditor
          client={client}
          target={editor}
          onClose={() => setEditor(null)}
          onSaved={(s, made) => {
            setEditor(null);
            notify(t(made ? "shorts.queued" : "shorts.saved", { title: s.title }));
            void load();
          }}
        />
      )}
      {deleting && (
        <ConfirmDialog
          title={t("shorts.delete_title")}
          body={<p>{t("shorts.delete_body", { title: deleting.title })}</p>}
          confirm={t("shorts.delete")}
          danger
          onClose={() => setDeleting(null)}
          onSubmit={async () => {
            try {
              const r = await client.deleteShort(deleting.id);
              setState({ status: "ready", shorts: r.shorts });
              notify(t("shorts.deleted", { title: deleting.title }));
            } catch (e) {
              notify(errorMessage(errorCode(e)), "error");
            }
            setDeleting(null);
          }}
        />
      )}
      {playing?.url && (
        <Modal title={playing.title} onClose={() => setPlaying(null)} testId="short-player" wide>
          <video className="player-video short-player-video" src={playing.url} controls autoPlay tabIndex={0} data-autofocus aria-label={playing.title} data-testid="short-player-video" />
          <div className="modal-actions">
            <button type="button" className="button" onClick={() => setPlaying(null)} data-testid="short-player-close">
              {t("common.close")}
            </button>
          </div>
        </Modal>
      )}
    </div>
  );
}
