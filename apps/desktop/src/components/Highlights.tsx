import { useCallback, useEffect, useState } from "react";
import { errorCode } from "../ipc/errors";
import type { ChatModelDto, HighlightCandidateDto, HighlightClient, HighlightSettingsDto, ItemHighlightsDto, TranscriptClient, TranscriptDto } from "../ipc/types";
import { formatDuration } from "../format";
import { t, tn } from "../i18n";
import { ConfirmDialog } from "./Dialogs";
import { suggestError } from "./TagSuggest";
import { transcriptName } from "./ShortCaptions";

type Notify = (text: string, tone?: "info" | "error") => void;

export const DEFAULT_HIGHLIGHT_URL = "https://openrouter.ai/api/v1";

const usable = (tr: TranscriptDto) => (tr.status === "ready" || tr.status === "partial" || tr.status === "stale") && tr.segmentCount > 0;
const openJob = (v: ItemHighlightsDto | null) => !!v?.job && (v.job.status === "queued" || v.job.status === "running" || v.job.status === "blocked");

/**
 * The chat API for Shorts highlight suggestions in Settings (STATE.md
 * F9.4, SPEC AI-D02, AI-D07, ADR-0043). Its own setting, apart from tag
 * suggestions, so tags can stay on a small local model. "Check and save"
 * asks one short question; an address other than this PC is asked about
 * first, with what is sent and what never is.
 */
export function HighlightApiBlock({ client, notify }: { client: HighlightClient; notify: Notify }) {
  const [view, setView] = useState<HighlightSettingsDto | null>(null);
  const [busy, setBusy] = useState(false);
  const [editing, setEditing] = useState(false);
  const [url, setUrl] = useState(DEFAULT_HIGHLIGHT_URL);
  const [model, setModel] = useState("");
  /** Empty: keep the saved key (or none). */
  const [keyText, setKeyText] = useState("");
  const [dropKey, setDropKey] = useState(false);
  const [privateRouting, setPrivateRouting] = useState(true);
  const [checkError, setCheckError] = useState<string | null>(null);
  const [askRemote, setAskRemote] = useState<string | null>(null);
  /** The API's own model list; null until loaded for `modelsFor`. */
  const [models, setModels] = useState<ChatModelDto[] | null>(null);
  const [modelsFor, setModelsFor] = useState<string | null>(null);
  const [modelsBusy, setModelsBusy] = useState(false);
  const [modelsError, setModelsError] = useState<string | null>(null);
  const fail = useCallback((e: unknown) => notify(suggestError(errorCode(e)), "error"), [notify]);
  useEffect(() => {
    client.getHighlightApi().then(setView, fail);
  }, [client, fail]);

  const save = async (allowRemote: boolean) => {
    setBusy(true);
    setCheckError(null);
    try {
      const key = dropKey ? "" : keyText !== "" ? keyText : null;
      setView(await client.setHighlightApi(url.trim(), model.trim(), key, allowRemote, privateRouting));
      setEditing(false);
      setKeyText("");
      setDropKey(false);
      notify(t("highlights.api_saved"));
    } catch (e) {
      const code = errorCode(e);
      if (code === "URL_BLOCKED" && !allowRemote) setAskRemote(url.trim());
      else setCheckError(suggestError(code));
    } finally {
      setBusy(false);
    }
  };

  const keyArg = dropKey ? "" : keyText !== "" ? keyText : null;
  const loadModels = useCallback(
    async (address: string, key: string | null) => {
      const target = address.trim();
      if (!target) return;
      setModelsBusy(true);
      setModelsError(null);
      setModelsFor(target);
      try {
        setModels(await client.listChatModels(target, key));
      } catch (e) {
        setModels(null);
        setModelsError(suggestError(errorCode(e)));
      } finally {
        setModelsBusy(false);
      }
    },
    [client],
  );

  const showForm = !!view && (editing || !view.api);
  // The list is read once when the form opens, and again when the address changes.
  useEffect(() => {
    if (showForm && modelsFor === null) void loadModels(url, null);
  }, [showForm, modelsFor, url, loadModels]);

  if (!view) return null;
  const api = view.api;
  const picked = models?.find((m) => m.id === model.trim());
  const startEdit = () => {
    setUrl(api?.url ?? DEFAULT_HIGHLIGHT_URL);
    setModel(api?.model ?? "");
    setPrivateRouting(api?.privateRouting ?? true);
    setKeyText("");
    setDropKey(false);
    setCheckError(null);
    setModelsFor(null);
    setEditing(true);
  };
  return (
    <div data-testid="highlight-api" data-state={api ? "set" : "none"}>
      <p className="muted small">{t("highlights.intro")}</p>
      {api && !showForm && (
        <div className="model-row">
          <p className="small" data-testid="highlight-api-summary">
            {t("suggest.api_summary", { model: api.model, url: api.url })}
          </p>
          <p className="muted small">
            {api.local ? t("highlights.api_local") : t("highlights.api_remote")}
            {api.hasKey && <> {t("search_index.api_has_key")}</>}
            {!api.local && api.privateRouting && <> {t("highlights.private_on")}</>}
          </p>
          <div className="actions">
            <button type="button" className="button" disabled={busy} onClick={startEdit} data-testid="highlight-api-edit">
              {t("search_index.api_change")}
            </button>
            <button
              type="button"
              className="link-button"
              disabled={busy}
              onClick={() => {
                setBusy(true);
                client
                  .clearHighlightApi()
                  .then(setView, fail)
                  .finally(() => setBusy(false));
              }}
              data-testid="highlight-api-clear"
            >
              {t("search_index.api_forget")}
            </button>
          </div>
        </div>
      )}
      {showForm && (
        <form
          className="api-form"
          data-testid="highlight-api-form"
          onSubmit={(e) => {
            e.preventDefault();
            void save(false);
          }}
        >
          <p className="muted small">{t("highlights.api_intro")}</p>
          <label className="field">
            <span>{t("search_index.api_url")}</span>
            <input
              type="url"
              value={url}
              onChange={(e) => setUrl(e.target.value)}
              onBlur={() => {
                if (url.trim() && url.trim() !== modelsFor) void loadModels(url, keyArg);
              }}
              placeholder={DEFAULT_HIGHLIGHT_URL}
              spellCheck={false}
              data-testid="highlight-api-url"
              required
            />
          </label>
          <label className="field">
            <span>{t("search_index.api_model")}</span>
            <input
              type="text"
              value={model}
              onChange={(e) => setModel(e.target.value)}
              placeholder={models?.length ? t("highlights.models.pick") : t("highlights.model_placeholder")}
              spellCheck={false}
              autoComplete="off"
              list={models?.length ? "highlight-models" : undefined}
              data-testid="highlight-api-model"
              required
            />
          </label>
          {models && models.length > 0 && (
            <datalist id="highlight-models" data-testid="highlight-models">
              {models.map((m) => (
                <option key={m.id} value={m.id}>
                  {modelLabel(m)}
                </option>
              ))}
            </datalist>
          )}
          <div className="highlight-models-row">
            <span className="muted small" role="status" data-testid="highlight-models-status">
              {modelsBusy ? t("highlights.models.loading") : modelsError ? t("highlights.models.failed", { reason: modelsError }) : models ? tn("highlights.models.count", models.length) : ""}
            </span>
            <button type="button" className="link-button" disabled={modelsBusy || !url.trim()} onClick={() => void loadModels(url, keyArg)} data-testid="highlight-models-load">
              {t("highlights.models.reload")}
            </button>
          </div>
          {picked?.structured === false && (
            <p className="warning small" data-testid="highlight-model-unstructured">
              {t("highlights.models.unstructured")}
            </p>
          )}
          <label className="field">
            <span>{t("search_index.api_key")}</span>
            <input
              type="password"
              value={keyText}
              onChange={(e) => setKeyText(e.target.value)}
              placeholder={api?.hasKey ? t("search_index.api_key_saved") : t("search_index.api_key_none")}
              autoComplete="off"
              disabled={dropKey}
              data-testid="highlight-api-key"
            />
          </label>
          {api?.hasKey && (
            <label className="check">
              <input type="checkbox" checked={dropKey} onChange={(e) => setDropKey(e.target.checked)} />
              {t("search_index.api_key_drop")}
            </label>
          )}
          <label className="check">
            <input type="checkbox" checked={privateRouting} onChange={(e) => setPrivateRouting(e.target.checked)} data-testid="highlight-api-private" />
            {t("highlights.private")}
          </label>
          {checkError && (
            <p className="warning small" role="alert" data-testid="highlight-api-error">
              {checkError}
            </p>
          )}
          <div className="actions">
            <button type="submit" className="button button-primary" disabled={busy || !url.trim() || !model.trim()} data-testid="highlight-api-save">
              {busy ? t("search_index.api_checking") : t("search_index.api_check")}
            </button>
            {api && (
              <button type="button" className="link-button" disabled={busy} onClick={() => setEditing(false)}>
                {t("common.cancel")}
              </button>
            )}
          </div>
        </form>
      )}
      {askRemote && (
        <ConfirmDialog
          title={t("highlights.remote.title")}
          body={
            <div data-testid="highlight-remote">
              <p>{t("highlights.remote.body", { url: askRemote, model: model.trim() })}</p>
              <p className="small">{t("highlights.remote.sent")}</p>
              <p className="small">{t("highlights.remote.not_sent")}</p>
              <p className="muted small">{privateRouting ? t("highlights.remote.private_on") : t("highlights.remote.private_off")}</p>
              <p className="muted small">{t("highlights.remote.offline")}</p>
            </div>
          }
          confirm={t("search_index.remote.agree")}
          onClose={() => setAskRemote(null)}
          onSubmit={async () => {
            setAskRemote(null);
            await save(true);
          }}
        />
      )}
    </div>
  );
}

/** "Google: Gemini 2.5 Flash · 1,048k context". */
function modelLabel(m: ChatModelDto): string {
  const parts = [m.name ?? m.id];
  if (m.contextLength) parts.push(t("highlights.models.context", { k: Math.round(m.contextLength / 1000).toLocaleString() }));
  if (m.structured === false) parts.push(t("highlights.models.no_schema"));
  return parts.join(" · ");
}

/** "≈ 18,234 characters sent in 1 request · 5,120 + 312 tokens · 2 of 4 kept". */
function runLine(v: ItemHighlightsDto): string | null {
  const r = v.lastRun;
  if (!r) return null;
  const parts = [t("highlights.run.sent", { chars: r.sentChars.toLocaleString(), requests: r.requests, model: r.model })];
  if (r.tokensIn !== null || r.tokensOut !== null) parts.push(t("highlights.run.tokens", { in: (r.tokensIn ?? 0).toLocaleString(), out: (r.tokensOut ?? 0).toLocaleString() }));
  if (!r.errorCode) parts.push(t("highlights.run.kept", { kept: r.kept, proposed: r.proposed }));
  return parts.join(" · ");
}

/**
 * AI highlight suggestions in a video's details (STATE.md F9.4, SPEC
 * SHO-11, SHO-13, AI-D01…D08). The model reads the transcript's text only
 * and suggests moments; each one is checked before it is shown. Nothing
 * becomes a clip until the user accepts it, and then only as a draft on
 * the Shorts screen: making the video is a separate step.
 */
export function ItemHighlights({ client, itemId, onOpenShorts, onPlayAt }: { client: HighlightClient & TranscriptClient; itemId: string; onOpenShorts?: () => void; onPlayAt?: (ms: number) => void }) {
  const [view, setView] = useState<ItemHighlightsDto | null>(null);
  const [transcripts, setTranscripts] = useState<TranscriptDto[] | null>(null);
  const [chosen, setChosen] = useState<string | null>(null);
  const [hasApi, setHasApi] = useState<boolean | null>(null);
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState<{ text: string; warn: boolean } | null>(null);

  const reload = useCallback(() => client.listHighlights(itemId).then(setView, () => setView(null)), [client, itemId]);
  useEffect(() => {
    let live = true;
    setView(null);
    setNote(null);
    client.listHighlights(itemId).then(
      (v) => live && setView(v),
      () => live && setView(null),
    );
    client.listTranscripts(itemId).then(
      (l) => {
        if (!live) return;
        const ok = l.transcripts.filter(usable);
        setTranscripts(ok);
        setChosen((c) => (c && ok.some((x) => x.id === c) ? c : (ok[0]?.id ?? null)));
      },
      () => live && setTranscripts([]),
    );
    client.getHighlightApi().then(
      (s) => live && setHasApi(s.api !== null),
      () => live && setHasApi(false),
    );
    return () => {
      live = false;
    };
  }, [client, itemId]);

  // A transcript made while the details are open (Transcript above) shows
  // up here without reopening them.
  const none = transcripts !== null && transcripts.length === 0;
  useEffect(() => {
    if (!none) return;
    const id = setInterval(() => {
      client.listTranscripts(itemId).then(
        (l) => {
          const ok = l.transcripts.filter(usable);
          if (ok.length === 0) return;
          setTranscripts(ok);
          setChosen(ok[0]!.id);
        },
        () => undefined,
      );
    }, 2000);
    return () => clearInterval(id);
  }, [none, client, itemId]);

  // The API set in Settings while the details are open shows up here too.
  useEffect(() => {
    if (hasApi !== false) return;
    const id = setInterval(() => {
      client.getHighlightApi().then(
        (s) => s.api !== null && setHasApi(true),
        () => undefined,
      );
    }, 2000);
    return () => clearInterval(id);
  }, [hasApi, client]);

  const running = openJob(view);
  useEffect(() => {
    if (!running) return;
    const id = setInterval(() => void reload(), 1000);
    return () => clearInterval(id);
  }, [running, reload]);

  const ask = async (force: boolean) => {
    if (!chosen) return;
    setBusy(true);
    setNote(null);
    try {
      const v = await client.suggestHighlights(itemId, chosen, force);
      setView(v);
      if (v.outcome === "current") setNote({ text: t("highlights.item.current"), warn: false });
    } catch (e) {
      setNote({ text: suggestError(errorCode(e)), warn: true });
    } finally {
      setBusy(false);
    }
  };

  const decide = async (c: HighlightCandidateDto, accept: boolean) => {
    setBusy(true);
    setNote(null);
    try {
      const v = await client.decideHighlight(c.id, accept);
      setView(v);
      if (accept) setNote({ text: t("highlights.item.accepted", { title: c.title }), warn: false });
    } catch (e) {
      setNote({ text: suggestError(errorCode(e)), warn: true });
    } finally {
      setBusy(false);
    }
  };

  const list = view?.candidates ?? [];
  const run = view?.lastRun ?? null;
  const failedJob = view?.job && view.job.status === "failed" ? view.job : null;
  const blocked = view?.job?.status === "blocked";
  return (
    <section data-testid="inspector-highlights" aria-busy={busy || running}>
      <h4>{t("highlights.item.title")}</h4>
      {transcripts !== null && transcripts.length === 0 && (
        <p className="muted small" data-testid="highlights-no-transcript">
          {t("highlights.item.no_transcript")}
        </p>
      )}
      {hasApi === false && transcripts !== null && transcripts.length > 0 && (
        <p className="muted small" data-testid="highlights-no-api">
          {t("highlights.item.no_api")}
        </p>
      )}
      {transcripts && transcripts.length > 1 && (
        <label className="field">
          <span>{t("shorts.captions.transcript")}</span>
          <select value={chosen ?? ""} onChange={(e) => setChosen(e.target.value)} data-testid="highlights-transcript">
            {transcripts.map((tr) => (
              <option key={tr.id} value={tr.id}>
                {transcriptName(tr)}
              </option>
            ))}
          </select>
        </label>
      )}
      {running && (
        <p className="small" role="status" data-testid="highlights-running">
          {blocked ? t("highlights.item.blocked") : t("highlights.item.running")}
        </p>
      )}
      {!running && failedJob && (
        <p className="warning small" role="alert" data-testid="highlights-failed">
          {t("highlights.item.failed", { reason: suggestError(failedJob.errorCode ?? "INTERNAL_ERROR") })}
        </p>
      )}
      {run && !running && (
        <p className="muted small" data-testid="highlights-run">
          {runLine(view!)}
        </p>
      )}
      {!running && run && !run.errorCode && run.kept === 0 && (
        <p className="muted small" data-testid="highlights-none">
          {t("highlights.item.none")}
        </p>
      )}
      {list.length > 0 && (
        <ol className="highlight-list" data-testid="highlight-list">
          {list.map((c) => (
            <li key={c.id} className="highlight" data-testid="highlight" data-state={c.state}>
              <div className="highlight-head">
                {onPlayAt ? (
                  <button type="button" className="link-button" onClick={() => onPlayAt(c.startMs)} title={t("shorts.lines.play", { time: formatDuration(c.startMs) })} data-testid="highlight-play">
                    {formatDuration(c.startMs)} – {formatDuration(c.endMs)}
                  </button>
                ) : (
                  <span className="muted small">
                    {formatDuration(c.startMs)} – {formatDuration(c.endMs)}
                  </span>
                )}
                <span className="muted small"> ({formatDuration(c.endMs - c.startMs)})</span>
              </div>
              <p className="highlight-title" data-testid="highlight-title">
                {c.title}
              </p>
              {c.reason && <p className="muted small">{c.reason}</p>}
              <blockquote className="small" data-testid="highlight-quote">
                “{c.quote}”
              </blockquote>
              {c.state === "accepted" ? (
                <p className="small" data-testid="highlight-accepted">
                  {t("highlights.item.draft")}{" "}
                  {onOpenShorts && (
                    <button type="button" className="link-button" onClick={onOpenShorts} data-testid="highlight-open-shorts">
                      {t("highlights.item.open_shorts")}
                    </button>
                  )}
                </p>
              ) : (
                <div className="actions">
                  <button type="button" className="button" disabled={busy} onClick={() => void decide(c, true)} aria-label={t("highlights.item.accept_label", { title: c.title })} data-testid="highlight-accept">
                    {t("highlights.item.accept")}
                  </button>
                  <button type="button" className="link-button" disabled={busy} onClick={() => void decide(c, false)} aria-label={t("highlights.item.reject_label", { title: c.title })} data-testid="highlight-reject">
                    {t("highlights.item.reject")}
                  </button>
                </div>
              )}
            </li>
          ))}
        </ol>
      )}
      {note && (
        <p className={note.warn ? "warning small" : "muted small"} role={note.warn ? "alert" : "status"} data-testid="highlights-note">
          {note.text}
        </p>
      )}
      {hasApi && transcripts && transcripts.length > 0 && (
        <div className="actions">
          <button type="button" className="button" disabled={busy || running || !chosen} onClick={() => void ask(run !== null && !run.errorCode)} data-testid="highlights-ask">
            {run && !run.errorCode ? t("highlights.item.again") : t("highlights.item.ask")}
          </button>
        </div>
      )}
      <p className="muted small">{t("highlights.item.hint")}</p>
    </section>
  );
}
