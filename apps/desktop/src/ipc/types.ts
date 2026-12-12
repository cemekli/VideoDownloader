// Frontend view of backend DTOs (SPEC §18). The UI never talks to the
// filesystem, shell or network directly; everything goes through a client.

export type Platform = "youtube" | "facebook" | "instagram" | "tiktok" | "x" | "vk" | "dailymotion" | "twitch" | "reddit" | "generic" | "local";
export const PLATFORMS: Platform[] = ["youtube", "facebook", "instagram", "tiktok", "x", "vk", "dailymotion", "twitch", "reddit", "generic", "local"];

export type ItemKind = "bookmark" | "remote_video" | "local_video";
export const ITEM_KINDS: ItemKind[] = ["bookmark", "remote_video", "local_video"];

/**
 * Derived from MediaAsset records and their storage root on the backend,
 * never from `kind` (INV-02). `disconnected`: the drive holding the file is
 * not reachable now, which is not the same as the file being gone (DATA-09).
 */
export type LocalState = "bookmark_only" | "local_ready" | "disconnected" | "missing";

export interface SnippetPart {
  text: string;
  highlight: boolean;
}

/** A real substring of one field. Rendered as text, never as HTML (SEA-03). */
export interface Snippet {
  /** `transcript`: words said in the video (F6.4). `meaning`: a passage close in meaning (F7.2), nothing highlighted. `on_screen`: text read on screen (F7.4). */
  field: "title" | "description" | "creator" | "notes" | "tags" | "transcript" | "meaning" | "on_screen";
  parts: SnippetPart[];
  cutStart: boolean;
  cutEnd: boolean;
}

export interface LibraryItemDto {
  id: string;
  title: string;
  platform: Platform;
  kind: ItemKind;
  localState: LocalState;
  /** Unknown duration is null, never 0 (SPEC §11.1). */
  durationMs: number | null;
  tags: string[];
  /** Local thumbnail protocol URL; null when there is none yet. */
  thumbnailUrl: string | null;
  addedAt: number;
  isFavorite: boolean;
  archived: boolean;
  /** Set while the item is in Recently removed (§7.3). */
  removedAt: number | null;
  /** Only with a search text. */
  snippet: Snippet | null;
  /** Where the search text was said, grouped under the item (F6.4, SEA-06); only with a search text. */
  transcript: TranscriptMatchesDto | null;
  /** Passages close in meaning to the search text (F7.2); only in a hybrid result. */
  meaning: TranscriptMatchesDto | null;
  /**
   * Where the search text was read on screen (F7.4, SEA-08), kept apart from speech: `provenance` is
   * `ocr`, `transcriptId` is empty, each moment's `segmentId` names an on-screen line; only with a search text.
   */
  onScreen: TranscriptMatchesDto | null;
  /** Why a hybrid result is where it is (SEA-07): its rank in each search, null when not found that way. */
  foundBy: FoundBy | null;
}

export interface FoundBy {
  words: number | null;
  meaning: number | null;
}

/** One place in a transcript; it opens at the start of the segment holding the matched word (PLAY-06). */
export interface MomentDto {
  segmentId: string;
  startMs: number;
  endMs: number;
  snippet: Snippet;
}

/** A search text's matches in one transcript of an item (F6.4, §16.2). */
export interface TranscriptMatchesDto {
  transcriptId: string;
  language: string;
  /** `ocr`: text read on screen (F7.4). */
  provenance: TranscriptProvenance | "ocr";
  /** Only up to `coveredMs` was transcribed. */
  partial: boolean;
  coveredMs: number | null;
  /** The first few, in time order. */
  moments: MomentDto[];
  /** All matches in this transcript. */
  total: number;
}

/** A Markdown note; every timecode in it comes from a stored segment (F6.5). */
export interface NotePreview {
  fileName: string;
  markdown: string;
  moments: number;
}

export interface NoteExport {
  saved: boolean;
  fileName: string | null;
  moments: number;
}

/** `get_moment`: a search moment checked again before the player seeks (§16.2). */
export interface MomentTarget {
  itemId: string;
  transcriptId: string;
  segmentId: string;
  startMs: number;
  endMs: number;
}

/** `inbox`: not archived and in no manual collection; `removed`: Recently removed (§7.3). */
export type LibraryView = "all" | "inbox" | "favorites" | "recent" | "archive" | "removed";
export type SortKey = "relevance" | "added" | "title" | "duration" | "published";

export interface ListQuery {
  text: string;
  view: LibraryView;
  platforms: Platform[];
  kinds: ItemKind[];
  /** Items carrying any of these tags. */
  tagIds?: string[];
  /** Direct members of a manual collection. */
  collectionId?: string | null;
  /** Its stored rules replace the filters above; chips narrow further. */
  smartCollectionId?: string | null;
  sort: SortKey;
  descending: boolean;
  offset: number;
  limit: number;
  /** Add search by meaning (F7.2); only with a text and the relevance sort. */
  meaning?: boolean;
}

/**
 * Search by meaning for a page: null when it does not apply; `available` (asked without it, it can run);
 * `used` (hybrid result); otherwise why it is off.
 */
export type MeaningStatus = "available" | "used" | "no_api" | "no_index" | "other_model" | "offline" | "failed";

export interface ItemPage {
  total: number;
  offset: number;
  items: LibraryItemDto[];
  /** `no_searchable_terms`: the text had no letter or digit; the filtered library is shown (SEA-04). */
  notice: "no_searchable_terms" | null;
  meaning: MeaningStatus | null;
}

export interface AssetDto {
  id: string;
  /** Last path component only; full paths stay in the backend. */
  fileName: string;
  rootLabel: string;
  rootStatus: "unknown" | "available" | "disconnected" | "inaccessible";
  integrityState: "unknown" | "verified" | "missing" | "corrupt" | "modified";
  sizeBytes: number | null;
  container: string | null;
  videoCodec: string | null;
  width: number | null;
  height: number | null;
  durationMs: number | null;
}

export interface ItemDetail {
  item: LibraryItemDto;
  canonicalUrl: string | null;
  creator: string | null;
  description: string | null;
  notes: string;
  publishedAt: number | null;
  publishedDate: string | null;
  metadataStatus: "pending" | "fetching" | "ready" | "partial" | "failed";
  updatedAt: number;
  archived: boolean;
  assets: AssetDto[];
  tagRefs: TagRef[];
  collectionIds: string[];
  /** Sent back with `setNotes`; REVISION_CONFLICT when it moved. */
  revision: number;
}

export type ImportSource = "files" | "folder";

export interface ImportSummary {
  /** false when the dialog was closed without a choice. */
  picked: boolean;
  imported: number;
  alreadyImported: number;
  duplicates: number;
  rejected: number;
  skipped: number;
  ignored: number;
  canceled: boolean;
  /** SPEC §19 code of the first refused file. */
  firstError: string | null;
}

/** Imports the UI did not start itself (files dropped on the window). */
export type ImportStatus = { phase: "started" } | { phase: "finished"; summary: ImportSummary } | { phase: "failed"; error: DomainError };

export type Unlisten = () => void;

/** An item that already holds the content of a URL (CAP-06). */
export interface ExistingItem {
  item: LibraryItemDto;
  /** In Recently removed: offer Restore / Cancel (§7.3, AC-45). */
  removed: boolean;
  matchedBy: "canonical_url" | "alias" | "source_id";
}

/** `check_url`: offline validation as the user types. Nothing is written. */
export interface UrlCheck {
  platform: Platform;
  shape: "video" | "collection" | "short_link" | "unknown";
  /** Canonical form only; the typed text is never echoed back (CAP-08). */
  canonicalUrl: string;
  /** Title a new bookmark gets until metadata arrives (CAP-04). */
  title: string;
  existing: ExistingItem | null;
  /** Non-blocking §19 codes, e.g. PLAYLIST_UNSUPPORTED. */
  warnings: string[];
}

export interface SaveUrlResult {
  /** `existing`: nothing was written; the URL belongs to `item`. */
  outcome: "created" | "existing";
  item: LibraryItemDto;
  removed: boolean;
  matchedBy: ExistingItem["matchedBy"] | null;
  warnings: string[];
}

// ---- Organize (STATE.md F2.1–F2.3, SPEC §7.3) ----

export interface TagRef {
  id: string;
  name: string;
}

export interface UndoInfo {
  kind: string;
  size: number;
}

/** Counts of a bulk or single operation (ORG-05). */
export interface OpResult {
  changed: number;
  /** Already in that state. */
  unchanged: number;
  /** Gone or in Recently removed. */
  failed: number;
  /** Set when Undo now reverts this operation. */
  undo: UndoInfo | null;
}

export interface UndoResult {
  kind: string;
  applied: number;
  /** Changed again since; left alone. */
  skipped: number;
}

export interface CollectionDto {
  id: string;
  name: string;
  parentId: string | null;
  depth: number;
  items: number;
}

/** Rules v1: every condition must hold (§7.3). */
export interface SmartRules {
  text: string;
  platforms: Platform[];
  kinds: ItemKind[];
  tagIds: string[];
  collectionIds: string[];
  favoriteOnly: boolean;
  includeArchived: boolean;
  addedWithinDays: number | null;
  minDurationMs: number | null;
  maxDurationMs: number | null;
}

export interface SmartCollectionDto {
  id: string;
  name: string;
  rules: SmartRules;
  /** A tag or collection it names is gone. */
  invalid: boolean;
}

export interface TagDto {
  id: string;
  name: string;
  items: number;
}

export interface Sidebar {
  collections: CollectionDto[];
  smartCollections: SmartCollectionDto[];
  tags: TagDto[];
  counts: { inbox: number; removed: number; duplicates: number; orphans: number; suggestions: number };
}

export type ChildPolicy = "move_up" | "delete_all";

export interface NamedRef {
  id: string;
  name: string;
}

export interface DeleteResult {
  items: number;
  /** Managed originals kept in Orphaned media. */
  orphaned: number;
  files: { deleted: number; failed: number };
}

export interface DuplicateDto {
  id: string;
  reason: string;
  createdAt: number;
  a: LibraryItemDto;
  b: LibraryItemDto;
}

/** What a merge will do, shown before it runs (ORG-11). */
export interface MergePreview {
  target: LibraryItemDto;
  source: LibraryItemDto;
  notesAfter: string;
  tagsToAdd: TagRef[];
  collectionsToAdd: NamedRef[];
  mediaToMove: string[];
  aliasUrl: string | null;
  becomesFavorite: boolean;
}

export interface OrphanDto {
  id: string;
  fileName: string;
  rootLabel: string;
  rootStatus: string;
  sizeBytes: number | null;
  formerTitle: string | null;
  orphanedAt: number;
}

export interface OrganizeClient {
  getSidebar(): Promise<Sidebar>;
  undo(): Promise<UndoResult | null>;
  tagItems(itemIds: string[], name: string): Promise<OpResult>;
  untagItems(itemIds: string[], tagId: string): Promise<OpResult>;
  addToCollection(itemIds: string[], collectionId: string): Promise<OpResult>;
  removeFromCollection(itemIds: string[], collectionId: string): Promise<OpResult>;
  setFavorite(itemIds: string[], value: boolean): Promise<OpResult>;
  setArchived(itemIds: string[], value: boolean): Promise<OpResult>;
  removeItems(itemIds: string[]): Promise<OpResult>;
  restoreItems(itemIds: string[]): Promise<OpResult>;
  deleteItemsPermanently(itemIds: string[], deleteMedia: boolean): Promise<DeleteResult>;
  renameTag(id: string, name: string): Promise<OpResult>;
  mergeTags(sourceId: string, targetId: string): Promise<OpResult>;
  deleteTag(id: string): Promise<OpResult>;
  createCollection(name: string, parentId: string | null): Promise<NamedRef>;
  renameCollection(id: string, name: string): Promise<void>;
  moveCollection(id: string, parentId: string | null): Promise<void>;
  deleteCollection(id: string, policy: ChildPolicy): Promise<number>;
  saveSmartCollection(id: string | null, name: string, rules: SmartRules): Promise<NamedRef>;
  deleteSmartCollection(id: string): Promise<void>;
  setNotes(id: string, revision: number, notes: string): Promise<ItemDetail>;
  listDuplicates(): Promise<DuplicateDto[]>;
  previewMerge(candidateId: string, targetId: string): Promise<MergePreview>;
  mergeItems(candidateId: string, targetId: string): Promise<OpResult>;
  dismissDuplicate(candidateId: string): Promise<void>;
  listOrphans(): Promise<OrphanDto[]>;
  reimportOrphan(id: string): Promise<LibraryItemDto>;
  deleteOrphan(id: string): Promise<{ deleted: number; failed: number }>;
}

export interface LibraryClient extends OrganizeClient {
  listItems(query: ListQuery): Promise<ItemPage>;
  getItem(id: string): Promise<ItemDetail>;
  importMedia(source: ImportSource): Promise<ImportSummary>;
  onImportStatus(cb: (s: ImportStatus) => void): Promise<Unlisten>;
  checkUrl(url: string): Promise<UrlCheck>;
  saveUrl(url: string): Promise<SaveUrlResult>;
  restoreItem(id: string): Promise<LibraryItemDto>;
}

// ---- IPC contract v1 (tests/fixtures/ipc-contract.json, SPEC §18) ----

export interface Pong {
  nonce: number;
  contractVersion: number;
}

export interface AppStatus {
  appName: string;
  appVersion: string;
  contractVersion: number;
  os: string;
  arch: string;
  buildProfile: "debug" | "release";
}

export interface Diagnostics {
  /** SQLite compiled into the app (SPEC §16.1). */
  sqliteVersion: string;
  sqliteFts5: boolean;
  schemaVersion: number;
  /** This process holds the library lock (INV-13). */
  libraryLock: boolean;
  /** Launches handed over by a second instance (AC-38). */
  secondLaunches: number;
}

/** Where the UI gets its data from. Shown to the user so fixture data is never mistaken for a real library. */
export type BackendKind = "desktop" | "fixture";

/** SPEC §18.3. Codes are the stable strings from SPEC §19. */
export interface DomainError {
  code: string;
  messageKey: string;
  retryable: boolean;
  suggestedAction: string | null;
  diagnosticId: string;
  safeDetails: Record<string, string>;
}

export interface StatusClient {
  readonly kind: BackendKind;
  ping(nonce: number): Promise<Pong>;
  getStatus(): Promise<AppStatus>;
  getDiagnostics(): Promise<Diagnostics>;
}

// ---- Player, settings, portability (STATE.md F2.4–F2.8) ----

export type Theme = "dark" | "light" | "system";
export type UpdateCheck = "manual" | "automatic";

export interface Settings {
  offlineMode: boolean;
  theme: Theme;
  updateCheck: UpdateCheck;
  locale: string;
  onboardingCompletedAt: number | null;
  legalAckAt: number | null;
  activeDownloadRootId: string | null;
  /** CPU limit for local transcription (F6.6). */
  transcriptionCpu: CpuUse;
  /** Downloads that run at once (2, 4, 6 or 8); the rest wait in the queue. */
  concurrentDownloads: ConcurrentDownloads;
}

export const CONCURRENT_DOWNLOADS = [2, 4, 6, 8] as const;
export type ConcurrentDownloads = (typeof CONCURRENT_DOWNLOADS)[number];

/** How much of the CPU a transcription may use: 2 threads, half the cores, or all but one (max 8). */
export type CpuUse = "light" | "balanced" | "full";

export type SettingsPatch = Partial<Pick<Settings, "offlineMode" | "theme" | "updateCheck" | "locale" | "transcriptionCpu" | "concurrentDownloads">>;

export interface StorageOverview {
  /** Folder name only; paths stay in the backend. */
  label: string;
  isDefault: boolean;
  freeBytes: number | null;
  /** Inside OneDrive or a similar synced folder (§14.2, DATA-10). */
  cloudSynced: boolean;
}

export interface ExportResult {
  saved: boolean;
  items: number;
  mediaReferences: number;
  bytes: number;
  fileName: string | null;
}

export interface ImportRootPreview {
  id: string;
  kind: string;
  label: string;
  hasPath: boolean;
  references: number;
}

export interface ImportPreview {
  schemaVersion: number;
  exportedAt: string;
  appVersion: string;
  itemsNew: number;
  itemsMatched: number;
  itemsSkipped: number;
  removed: number;
  collections: number;
  smartCollections: number;
  tags: number;
  mediaReferences: number;
  absolutePaths: number;
  roots: ImportRootPreview[];
  unknownFields: number;
}

export interface PendingImport {
  token: string;
  fileName: string;
  preview: ImportPreview;
}

export type ConflictPolicy = "keep_existing" | "replace_user_fields";

export interface ApplyImport {
  token: string;
  policy: ConflictPolicy;
  useOriginalLocations: boolean;
}

export interface LibraryImportReport {
  itemsAdded: number;
  itemsMatched: number;
  itemsSkipped: number;
  removedReset: number;
  collectionsAdded: number;
  tagsAdded: number;
  smartCollectionsAdded: number;
  mediaLinked: number;
  mediaMissing: number;
  placeholderRoots: number;
  externalRoots: number;
  searchDocuments: number;
}

export interface BackupDto {
  name: string;
  kind: "manual" | "pre_restore" | "pre_migration";
  createdAt: number;
  sizeBytes: number;
}

export interface BackupPreview {
  /** Set when the file came from the dialog; pass it to `restoreBackup`. */
  token: string | null;
  name: string;
  schemaVersion: number;
  items: number;
  removed: number;
  collections: number;
  tags: number;
  mediaFiles: number;
}

export type RestoreRequest = { name: string; token?: undefined } | { token: string; name?: undefined };

export interface RestoreResult {
  items: number;
  removed: number;
  preRestoreBackup: string;
  migrated: number[];
  mediaMissing: number;
}

export type CodecSupport = "supported" | "unsupported" | "unknown";

export interface PlaybackSource {
  assetId: string;
  url: string;
  role: "original" | "preview";
  mediaKind: "video" | "audio";
  container: string | null;
  videoCodec: string | null;
  durationMs: number | null;
  available: boolean;
  support: CodecSupport;
}

export interface PlaybackState {
  assetId: string;
  positionMs: number;
  durationMs: number | null;
  lastPlayedAt: number;
  completed: boolean;
  resumable: boolean;
}

export interface PlaybackInfo {
  itemId: string;
  title: string;
  sources: PlaybackSource[];
  state: PlaybackState | null;
  hasSourceUrl: boolean;
}

export interface DataClient {
  getSettings(): Promise<Settings>;
  updateSettings(patch: SettingsPatch): Promise<Settings>;
  acknowledgeLegal(): Promise<Settings>;
  finishOnboarding(): Promise<Settings>;
  getStorageOverview(): Promise<StorageOverview>;
  chooseMediaFolder(): Promise<StorageOverview | null>;
  exportLibrary(includeAbsolutePaths: boolean): Promise<ExportResult>;
  previewLibraryImport(): Promise<PendingImport | null>;
  mapImportRoot(token: string, rootId: string): Promise<string | null>;
  applyLibraryImport(request: ApplyImport): Promise<LibraryImportReport>;
  cancelPending(token: string): Promise<void>;
  backupLibrary(): Promise<BackupDto>;
  listBackups(): Promise<BackupDto[]>;
  inspectBackup(name: string | null): Promise<BackupPreview | null>;
  restoreBackup(request: RestoreRequest): Promise<RestoreResult>;
  getPlayback(itemId: string): Promise<PlaybackInfo>;
  savePlaybackPosition(itemId: string, assetId: string, positionMs: number, durationMs: number | null): Promise<PlaybackState>;
  openExternally(assetId: string): Promise<void>;
  openSource(itemId: string): Promise<void>;
  relinkAsset(assetId: string): Promise<ItemDetail | null>;
}

// ---- Downloads, jobs and storage (F3.2–F3.10) ----

export type PresetId = "best" | "1080" | "720" | "audio";
export type ToolState = "ok" | "missing" | "blocked" | "checksum_mismatch" | "unavailable";

export interface ToolHealth {
  id: string;
  /** Only its own feature needs it (whisper-cli). */
  optional: boolean;
  /** Pinned version from the tool manifest. */
  version: string;
  reportedVersion: string | null;
  state: ToolState;
  code: string | null;
  license: string;
  source: string;
  provenance: string;
}

export interface ToolStatus {
  /** The first check is still running. */
  checking: boolean;
  ready: boolean;
  code: string | null;
  tools: ToolHealth[];
  checkedAt: number | null;
}

export type JobKind = "download" | "metadata" | "storage_move" | "model_download" | "fetch_captions" | "transcription" | "embedding" | "reindex" | "ocr" | "render_short" | "suggest_highlights";
export type JobStatus = "queued" | "blocked" | "running" | "retry_wait" | "pausing" | "paused" | "canceling" | "canceled" | "succeeded" | "failed";

export interface JobDto {
  id: string;
  kind: JobKind;
  itemId: string | null;
  itemTitle: string | null;
  /** The item's platform; a job blocked for a login offers to connect a session for it. */
  itemPlatform: Platform | null;
  status: JobStatus;
  phase: string | null;
  bytesDone: number | null;
  /** null: unknown total, progress is indeterminate (AC-09). */
  bytesTotal: number | null;
  /** yt-dlp's estimate while the total is unknown; shown as "about". */
  bytesEstimate: number | null;
  unitsDone: number | null;
  unitsTotal: number | null;
  preset: PresetId | null;
  attempts: number;
  maxAttempts: number;
  errorCode: string | null;
  /** What the tool or file system said (redacted); shown under "Details". */
  errorMessage: string | null;
  /** Bytes per second while downloading, when yt-dlp reports it. */
  speedBps: number | null;
  /** Seconds left while downloading, when yt-dlp estimates it. */
  etaSeconds: number | null;
  blockedReason: string | null;
  nextRetryAt: number | null;
  partialBytes: number;
  createdAt: number;
  updatedAt: number;
  finishedAt: number | null;
  canRetry: boolean;
  canCancel: boolean;
  canRemovePartial: boolean;
}

export interface Preset {
  id: PresetId;
  available: boolean;
  container: string | null;
  videoCodec: string | null;
  audioCodec: string | null;
  height: number | null;
  sizeBytes: number | null;
  sizeEstimateBytes: number | null;
  mayNotPlay: boolean;
  needsMerge: boolean;
}

export interface StorageUsage {
  managedMediaBytes: number;
  derivedBytes: number;
  stagingBytes: number;
  quotaBytes: number | null;
  freeBytes: number | null;
  lowSpace: boolean;
  quotaExceeded: boolean;
}

export interface DownloadOptions {
  itemId: string;
  metadataStatus: string;
  formatsKnown: boolean;
  presets: Preset[];
  offline: boolean;
  toolsReady: boolean;
  storage: StorageUsage;
  activeJobId: string | null;
  /** A live stream at the last metadata fetch: not downloaded (SPEC §6). */
  live: boolean;
}

export interface JobChanged {
  jobId: string;
  itemId: string | null;
}

/** "Clear finished" on Downloads and AI Processing. */
export interface ClearedJobs {
  cleared: number;
  freedBytes: number;
}

/** A folder that holds library files. No full path: the drive letter is enough to tell the disk. */
export interface StorageRootDto {
  id: string;
  kind: "managed_media" | "external_import";
  label: string;
  /** The Windows drive it was on (`F:`). */
  drive: string | null;
  status: "unknown" | "available" | "disconnected" | "inaccessible";
  files: number;
}

export interface LocatedDto {
  found: number;
  checked: number;
  roots: StorageRootDto[];
}

export interface DownloadClient {
  getToolHealth(): Promise<ToolStatus>;
  listJobs(): Promise<JobDto[]>;
  getDownloadOptions(itemId: string): Promise<DownloadOptions>;
  startDownload(itemId: string, preset: PresetId): Promise<JobDto>;
  fetchMetadata(itemId: string): Promise<string>;
  cancelJob(jobId: string): Promise<JobDto>;
  retryJob(jobId: string): Promise<JobDto>;
  removePartial(jobId: string): Promise<{ freedBytes: number }>;
  /** Takes completed, failed and canceled jobs off the list (open ones stay); partial files of failed/canceled downloads are deleted. */
  clearFinishedDownloads(): Promise<ClearedJobs>;
  getStorageUsage(): Promise<StorageUsage>;
  setStorageQuota(bytes: number | null): Promise<StorageUsage>;
  moveMediaFolder(): Promise<JobDto | null>;
  /** Folders that hold library files and whether each can be reached now (DATA-09). */
  listStorageRoots(): Promise<StorageRootDto[]>;
  /**
   * "Locate drive…": the backend asks where the folder is now (its drive got another letter) and points the
   * library there after checking its files are in it. Nothing is copied. `null` when the dialog was closed.
   */
  locateStorageRoot(rootId: string): Promise<LocatedDto | null>;
  /** Job and item changes from the backend; ids only. */
  onJobChanged(cb: (e: JobChanged) => void): Promise<() => void>;
}

/** §12.2 session states. */
export type SessionState = "not_connected" | "needs_verification" | "session_available" | "expired" | "unsupported";
export type SessionOperation = "metadata" | "download" | "verify";
/** A row of the Sessions screen: a platform, or `vkvideo` (VK Video, a second VK site with its own sign-in on vkvideo.ru). */
export type SessionSite = Platform | "vkvideo";

/** An authorized session (F5). The browser profile's folder never reaches the UI. */
export interface SessionDto {
  id: string;
  provider: Platform;
  /** The Sessions row it belongs to (`vkvideo` for a VK session signed in on vkvideo.ru). */
  site: SessionSite;
  label: string;
  method: "browser_cookies" | "cookie_file" | "app_profile";
  browser: string | null;
  /** The browser profile's name, e.g. `default-release`. */
  browserProfile: string | null;
  state: SessionState;
  consent: SessionOperation[];
  consentAt: number | null;
  lastVerifiedAt: number | null;
  /** A cookie file's cookies are stored (F5.3). Never the cookies themselves. */
  hasCookies: boolean;
}

export interface BrowserProfileDto {
  browser: "firefox";
  name: string;
  isDefault: boolean;
  hasCookies: boolean;
}

export interface SessionOverview {
  sessions: SessionDto[];
  browserProfiles: BrowserProfileDto[];
  providers: Platform[];
  /** The Sessions screen's rows: every provider, plus `vkvideo`. */
  sites: SessionSite[];
  /** This system keeps a cookie file's cookies in the OS secret store (Windows). */
  cookieFileSupported: boolean;
  /** The in-app sign-in window can be used (F5.7; same secret store, so Windows). */
  appSignInSupported: boolean;
}

/** What `verifySession` found (F5.4, SPEC §12.1). */
export type VerifyOutcome =
  | "verified"
  | "not_signed_in"
  | "cookie_access_failed"
  | "session_expired"
  | "access_denied"
  | "public_item"
  | "no_test_item"
  | "no_consent"
  | "not_runnable"
  | "failed";

export interface VerifyDto {
  outcome: VerifyOutcome;
  session: SessionDto;
  /** The item used for the test. */
  itemId: string | null;
  /** The §19 code behind a failure. */
  code: string | null;
}

/** Sessions (F5.2–F5.5, F5.7): connect a Firefox profile, a cookie file or the in-app sign-in to a platform with explicit consent. */
export interface SessionClient {
  listSessions(): Promise<SessionOverview>;
  connectSession(provider: SessionSite, browser: "firefox", browserProfile: string, scope: SessionOperation[]): Promise<SessionDto>;
  /** Opens a file dialog in the backend; `null` when it was closed. The file's path never reaches the UI. */
  connectSessionFile(provider: SessionSite, scope: SessionOperation[]): Promise<SessionDto | null>;
  /** Opens the in-app sign-in window on the site's sign-in page (F5.7). It has no access to the app. */
  startAppSignIn(provider: SessionSite): Promise<void>;
  /** Keeps the site's cookies from the sign-in window as a session and closes the window. */
  finishAppSignIn(provider: SessionSite, scope: SessionOperation[]): Promise<SessionDto>;
  cancelAppSignIn(): Promise<void>;
  reconnectSession(id: string, scope: SessionOperation[]): Promise<SessionDto>;
  verifySession(id: string): Promise<VerifyDto>;
  /** Opens the platform's sign-in page in the user's browser. */
  openSignIn(provider: SessionSite): Promise<void>;
  setSessionConsent(id: string, scope: SessionOperation[]): Promise<SessionDto>;
  clearSession(id: string): Promise<SessionDto>;
  deleteSession(id: string): Promise<void>;
}

/** Install state of a transcription model (F6.1). `pending`: agreed to, not verified yet. */
export type ModelStatus = "not_installed" | "pending" | "ready" | "missing" | "corrupt";

/** A catalog model with what the consent dialog shows (SPEC §17.1). No paths. */
export interface ModelDto {
  id: string;
  label: string;
  languages: string;
  /** null while the catalog entry is not pinned; such a model cannot be downloaded. */
  sizeBytes: number | null;
  license: string;
  /** The repository the file comes from. */
  source: string;
  /** Memory whisper.cpp lists for the model, not a measurement of ours. */
  upstreamMemoryMb: number;
  /** Our estimate of what a run needs (whisper's figure plus DTW and buffers). */
  needMemoryMb: number;
  /** Whether this PC has that memory now (F6.6, AI-A05). */
  fit: MemoryFit;
  status: ModelStatus;
  consentAt: number | null;
  verifiedAt: number | null;
  job: JobDto | null;
}

export interface ModelOverview {
  models: ModelDto[];
  freeBytes: number | null;
}

/** `tight`: the PC has the memory but not free now; `too_big`: not even with everything else closed. */
export type MemoryFit = "ok" | "tight" | "too_big" | "unknown";

export interface MemoryInfo {
  totalBytes: number;
  availableBytes: number;
}

/** State of whisper-cli as the tool check saw it; `unavailable`: no build for this system. */
export type TranscriberState = "ok" | "missing" | "blocked" | "checksum_mismatch" | "unavailable";

/** This PC as AI Processing shows it (SPEC §9.3, AI-A05). */
export interface MachineDto {
  memory: MemoryInfo | null;
  cores: number;
  cpuUse: CpuUse;
  /** Threads whisper gets under that limit. */
  threads: number;
  transcriber: TranscriberState;
  stagingFreeBytes: number | null;
}

export interface AiJobDto {
  job: JobDto;
  model: string | null;
  language: string | null;
  elapsedMs: number | null;
}

/** One index generation (SPEC §16.3): which API and model made its vectors and how far it got. */
export interface IndexDto {
  modelId: string;
  url: string;
  dims: number;
  /** Transcript chunks with a vector / all transcript chunks in the library. */
  done: number;
  total: number;
  createdAt: number;
  activatedAt: number | null;
}

/** The user's embedding API (F7.1, AI-C07). The key itself never comes back. */
export interface EmbeddingApiDto {
  url: string;
  model: string;
  dims: number;
  hasKey: boolean;
  /** The address is this PC: text does not leave it, works offline. */
  local: boolean;
  checkedAt: number;
}

/** Search by meaning (F7.1): the embedding API, the index searches use, a build beside it (AC-24). */
export interface SearchIndexDto {
  api: EmbeddingApiDto | null;
  active: IndexDto | null;
  building: IndexDto | null;
  /** The open or last index job (`embedding` or `reindex`). */
  job: JobDto | null;
  /** The active index was made with the API and model in the settings, so meaning searches can run. */
  searchable: boolean;
}

/** The AI Processing screen: this PC, the models and the transcription queue. */
export interface AiProcessing {
  machine: MachineDto;
  models: ModelOverview;
  /** Open jobs first (in run order), then the last finished ones. */
  jobs: AiJobDto[];
  searchIndex: SearchIndexDto;
}

/** Transcription models (F6.1, AC-20): nothing is downloaded until the user agrees in the consent dialog. */
export interface ModelClient {
  listModels(): Promise<ModelOverview>;
  /** `agreed` must be true; the backend refuses a download without consent. */
  downloadModel(modelId: string, agreed: boolean): Promise<ModelOverview>;
  verifyModel(modelId: string): Promise<ModelOverview>;
  /** Cancels an open download and removes the file and the consent. */
  removeModel(modelId: string): Promise<ModelOverview>;
  getAiProcessing(): Promise<AiProcessing>;
  /** Takes finished transcription jobs off AI Processing; transcripts stay. */
  clearFinishedAiJobs(): Promise<ClearedJobs>;
  getSearchIndex(): Promise<SearchIndexDto>;
  /**
   * Checks the API with one request and saves it. `key`: null keeps the saved key, "" removes it.
   * A host other than this PC is refused with URL_BLOCKED unless `allowRemote`.
   */
  setEmbeddingApi(url: string, model: string, key: string | null, allowRemote: boolean): Promise<SearchIndexDto>;
  clearEmbeddingApi(): Promise<SearchIndexDto>;
  /** Builds the index for the embedding API or adds what it misses; `rebuild` starts over beside the active one. */
  buildSearchIndex(rebuild: boolean): Promise<SearchIndexDto>;
  /** Cancels a build; the active index stays (AC-24). */
  cancelSearchIndex(): Promise<SearchIndexDto>;
  getScreenText(): Promise<ScreenTextDto>;
  /** The text on screen of one item (Details). */
  getItemScreenText(itemId: string): Promise<ItemScreenTextDto>;
  /** Reads the text on screen of every video not read with its file (`itemId` null), or of one item again. MODEL_MISSING without an OCR language. */
  readScreenText(itemId: string | null): Promise<ScreenTextDto>;
  /** Cancels the run for all videos; what it read stays. */
  cancelScreenText(): Promise<ScreenTextDto>;
}

/** Text on screen (F7.4, ADR-0039): Windows' own OCR, what was read, the run for all videos. */
export interface ScreenTextDto {
  /** This PC can read text on screen (Windows with an OCR language). */
  available: boolean;
  /** The language it reads (BCP 47). */
  language: string | null;
  /** Videos in the library / read with their file / could not be read / a run would read now. */
  videos: number;
  read: number;
  failed: number;
  pending: number;
  /** Lines of text on screen stored. */
  lines: number;
  /** The open or last run for all videos (`ocr`). */
  job: JobDto | null;
}

/** One line of text on screen; `id` opens it with `getMoment`. */
export interface ScreenLineDto {
  id: string;
  startMs: number;
  endMs: number;
  text: string;
}

/** The text on screen of one item, for Details (F7.4). */
export interface ItemScreenTextDto {
  available: boolean;
  language: string | null;
  /** The item has a video file to read. */
  hasVideo: boolean;
  /** Null when never read. */
  status: "ready" | "failed" | null;
  /** Read with the item's current file and reading rules. */
  current: boolean;
  errorCode: string | null;
  lines: ScreenLineDto[];
  /** The open or last run for this item alone. */
  job: JobDto | null;
}

/** Where a transcript came from (SPEC §11.5). */
export type TranscriptProvenance = "source_captions" | "generated_local" | "imported";
export type TranscriptStatus = "pending" | "processing" | "partial" | "ready" | "failed" | "canceled" | "stale";

/** One transcript of an item (F6.2). No paths, no caption URLs. */
export interface TranscriptDto {
  id: string;
  itemId: string;
  /** As the source names it: `tr`, `en`, `en-US`. */
  language: string;
  provenance: TranscriptProvenance;
  provider: string;
  /** Site captions: `manual` (the uploader's) or `automatic` (the site's speech recognition). */
  captionKind: "manual" | "automatic" | null;
  modelId: string | null;
  /** The pinned model revision (AI-A06). */
  modelVersion: string | null;
  status: TranscriptStatus;
  coveredMs: number | null;
  segmentCount: number;
  createdAt: number;
  updatedAt: number;
}

export interface TranscriptSegmentDto {
  id: string;
  startMs: number;
  endMs: number;
  /** Plain text from the source; always rendered as text, never as HTML. */
  text: string;
}

export interface TranscriptDetail {
  transcript: TranscriptDto;
  segments: TranscriptSegmentDto[];
  truncated: boolean;
}

export interface ItemTranscripts {
  itemId: string;
  transcripts: TranscriptDto[];
  /** The item's last site-captions job. */
  captionsJob: JobDto | null;
  /** The item has a link, so the site's captions can be fetched. */
  canFetchCaptions: boolean;
  /** The item's last local transcription job (F6.2, ADR-0028). */
  transcribeJob: JobDto | null;
  /** Label of the model that job uses ("Base", "Medium", ...). */
  transcribeModel: string | null;
  /** How long that job has run (to now while open), from when it started; null while queued. */
  transcribeElapsedMs: number | null;
  local: LocalTranscription;
}

/** Why "Transcribe on this PC" cannot run: no media file, no ready model, or whisper-cli missing. */
export type LocalBlocker = "no-media" | "no-model" | "no-tool";
export type TranscribeLanguage = "auto" | "tr" | "en";

export interface LocalTranscription {
  ready: boolean;
  reason: LocalBlocker | null;
  /** Models the user agreed to and that passed their check, smallest first. */
  models: ModelChoice[];
  languages: TranscribeLanguage[];
  /** This PC's memory, when known (F6.6). */
  memory: MemoryInfo | null;
  /** Staging space the item's audio needs, when its length is known. */
  diskNeedBytes: number | null;
  freeBytes: number | null;
}

export interface ModelChoice {
  id: string;
  label: string;
  needMemoryMb: number;
  fit: MemoryFit;
}

/** Transcripts (F6.2, AI-A01): the site's own captions first. */
export interface TranscriptClient {
  listTranscripts(itemId: string): Promise<ItemTranscripts>;
  getTranscript(transcriptId: string): Promise<TranscriptDetail>;
  /** Queues the site-captions job; one open job per item. */
  fetchCaptions(itemId: string): Promise<ItemTranscripts>;
  /** Queues a transcription of the item's file on this PC (AI-A02); works offline. */
  /** `allowLowMemory`: the user saw the memory warning and chose "use it anyway" (AI-A05); otherwise RESOURCE_LIMIT. */
  transcribeLocally(itemId: string, modelId: string, language: TranscribeLanguage, allowLowMemory?: boolean): Promise<ItemTranscripts>;
  deleteTranscript(transcriptId: string): Promise<ItemTranscripts>;
  /** Checks a search moment before seeking; INPUT_REJECTED `moment-gone` when its transcript changed (F6.4). */
  getMoment(segmentId: string): Promise<MomentTarget>;
  /** The Markdown note as it will be saved: title, source, notes, picked moments (F6.5, DATA-11). */
  previewNote(itemId: string, segmentIds: string[]): Promise<NotePreview>;
  /** Saves that note to a `.md` file the user picks; `saved: false` when the dialog was closed. */
  exportNote(itemId: string, segmentIds: string[]): Promise<NoteExport>;
}

/** The user's chat API for tag suggestions (F7.3, AI-C07). The key itself never comes back. */
export interface SuggestApiDto {
  url: string;
  model: string;
  hasKey: boolean;
  /** The address is this PC: text does not leave it, works offline. */
  local: boolean;
  checkedAt: number;
}

/** "Suggest for all": the run under way or the last one since the app started. */
export interface SuggestRunDto {
  running: boolean;
  /** Items looked at / all items. */
  done: number;
  total: number;
  /** Items the model was asked about; the rest were up to date or had no text. */
  asked: number;
  suggested: number;
  failed: number;
  /** Why the run stopped early, when it did. */
  errorCode: string | null;
  canceled: boolean;
  startedAt: number;
  finishedAt: number | null;
}

/** Tag suggestions (F7.3): the chat API, "Suggest for all" and how many suggestions wait. */
export interface TagSuggestDto {
  api: SuggestApiDto | null;
  run: SuggestRunDto | null;
  pending: number;
}

/** One pending suggestion (SPEC §11 `AIProposal`, AI-B02): nothing changes until it is accepted. */
export interface ProposalDto {
  id: string;
  itemId: string;
  type: "tag" | "topic" | "collection";
  value: string;
  /** The model that suggested it. */
  modelId: string;
}

export interface ItemSuggestions {
  /** `current`: the item's text did not change since the last suggestions (AI-B04). */
  outcome: "asked" | "current" | "no_text";
  proposals: ProposalDto[];
}

export interface DecideResult {
  /** The item's pending suggestions after the decision. */
  proposals: ProposalDto[];
  /** The "add tag" an accept made; Undo reverts it. */
  op: OpResult | null;
}

/** Pending tag suggestions with the same value across the library (review screen, ADR-0038). */
export interface ProposalGroupDto {
  /** The existing tag's name when there is one, else the spelling most suggestions used. */
  value: string;
  normalizedValue: string;
  /** The library already has a tag with this name. */
  tagExists: boolean;
  /** Newest item first. */
  items: { proposalId: string; itemId: string; title: string | null }[];
}

export interface DecideManyResult {
  decided: number;
  /** The one "add tag" an accept made for all the items; Undo reverts it. */
  op: OpResult | null;
}

/** Tag suggestions from the user's chat API (F7.3, ADR-0037). */
export interface SuggestClient {
  getTagSuggest(): Promise<TagSuggestDto>;
  /** Checks the API with one short question and saves it. `key`: null keeps the saved key, "" removes it. */
  setSuggestApi(url: string, model: string, key: string | null, allowRemote: boolean): Promise<TagSuggestDto>;
  clearSuggestApi(): Promise<TagSuggestDto>;
  /** Starts "Suggest for all"; `force` asks again for items that are up to date. */
  suggestAll(force: boolean): Promise<TagSuggestDto>;
  cancelSuggestAll(): Promise<TagSuggestDto>;
  listAiProposals(itemId: string): Promise<ProposalDto[]>;
  /** Asks the model for one item now; `force` asks again when nothing changed. */
  suggestTags(itemId: string, force: boolean): Promise<ItemSuggestions>;
  /** Accepts (adding the tag, named `name` when edited) or rejects a suggestion. */
  decideAiProposal(id: string, accept: boolean, name: string | null): Promise<DecideResult>;
  /** Every pending tag suggestion, grouped by value. */
  listAiProposalGroups(): Promise<ProposalGroupDto[]>;
  /** Accepts (one tag, `name` when edited, on every item) or rejects several suggestions at once. */
  decideAiProposals(ids: string[], accept: boolean, name: string | null): Promise<DecideManyResult>;
}

/** How a clip fills the 9:16 frame (SHO-03, ADR-0040). */
export type ShortFraming = "original" | "center" | "blur" | "manual";
export type ShortStatus = "draft" | "queued" | "rendering" | "ready" | "failed" | "stale";
/** Caption look (SHO-08): white with outline, white on a dark box, yellow with outline. */
export type CaptionStyle = "bold" | "box" | "yellow";

/** Burned-in captions from one transcript of the source (F9.3). */
export interface ShortCaptions {
  transcriptId: string;
  style: CaptionStyle;
}

/** Corrected caption text by transcript segment id; "" hides the line. The transcript never changes. */
export type CaptionOverrides = Record<string, string>;

/** One clip on the Shorts screen (F9.2). */
export interface ShortDto {
  id: string;
  title: string;
  description: string | null;
  sourceItemId: string | null;
  /** The source's title now; null when the source was deleted (SHO-07). */
  sourceTitle: string | null;
  startMs: number;
  endMs: number;
  framing: ShortFraming;
  /** Manual crop: 0 = left edge … 1000 = right edge. */
  position: number | null;
  captions: ShortCaptions | null;
  captionOverrides: CaptionOverrides;
  origin: "manual" | "ai_accepted";
  status: ShortStatus;
  errorCode: string | null;
  sizeBytes: number | null;
  /** Media protocol URL of the made file, when it is there to play. */
  url: string | null;
  createdAt: number;
  updatedAt: number;
  renderedAt: number | null;
  /** The open or last render. */
  job: JobDto | null;
}

export interface ShortsDto {
  shorts: ShortDto[];
}

export interface NewShortArgs {
  itemId: string;
  assetId: string;
  startMs: number;
  endMs: number;
  title: string;
  framing: ShortFraming;
  position: number | null;
  captions: ShortCaptions | null;
}

export interface ShortEditArgs {
  id: string;
  startMs: number;
  endMs: number;
  title: string;
  /** "" clears it; null keeps it. */
  description: string | null;
  framing: ShortFraming;
  position: number | null;
  captions: ShortCaptions | null;
  /** Replaces all corrections; null keeps them. */
  captionOverrides: CaptionOverrides | null;
}

/** Shortest and longest clip (SHO-02). */
export const SHORT_MIN_MS = 5_000;
export const SHORT_MAX_MS = 180_000;

/** Short clips cut from library videos (F9.2, SHO-01…04, 07, 09). */
export interface ShortClient {
  listShorts(): Promise<ShortsDto>;
  createShort(short: NewShortArgs): Promise<ShortDto>;
  updateShort(short: ShortEditArgs): Promise<ShortDto>;
  /** Queues the file to be made (again). */
  renderShort(id: string): Promise<ShortDto>;
  cancelShort(id: string): Promise<ShortDto>;
  /** Deletes the clip and its file; the source video stays. */
  deleteShort(id: string): Promise<ShortsDto>;
  revealShort(id: string): Promise<void>;
}

/** The chat API for Shorts highlight suggestions (F9.4, AI-D02). Its own setting, apart from tag suggestions; the key itself never comes back. */
/** One model a chat API offers (`GET {url}/models`), for the model picker. */
export interface ChatModelDto {
  id: string;
  /** Display name, when the API gives one (OpenRouter does). */
  name: string | null;
  contextLength: number | null;
  /** Takes a JSON schema answer format; null when the API does not say. */
  structured: boolean | null;
}

export interface HighlightApiDto {
  url: string;
  model: string;
  hasKey: boolean;
  /** This PC: text does not leave it, and it works offline. */
  local: boolean;
  /** OpenRouter is asked to use only providers that keep no data (AI-D07). */
  privateRouting: boolean;
  checkedAt: number;
}

export interface HighlightSettingsDto {
  /** null until the user sets and checks one. */
  api: HighlightApiDto | null;
  /** Candidates waiting for a decision in the library. */
  pending: number;
}

/** One suggested moment (AI-D03): only checked ones are shown. */
export interface HighlightCandidateDto {
  id: string;
  startMs: number;
  endMs: number;
  title: string;
  reason: string;
  /** Words from the transcript inside the range. */
  quote: string;
  /** The model's own order, 1 first (AI-D06: not a score). */
  rank: number;
  state: "proposed" | "accepted";
  /** The draft clip an accepted candidate became. */
  shortId: string | null;
}

/** What the last run sent where and what came back (AI-D02). */
export interface HighlightRunDto {
  model: string;
  url: string;
  local: boolean;
  errorCode: string | null;
  sentChars: number;
  requests: number;
  tokensIn: number | null;
  tokensOut: number | null;
  /** Answers the model gave / that passed the checks. */
  proposed: number;
  kept: number;
  createdAt: number;
}

export interface ItemHighlightsDto {
  candidates: HighlightCandidateDto[];
  lastRun: HighlightRunDto | null;
  /** The open or last suggestion job of the video. */
  job: JobDto | null;
  /** After suggestHighlights: queued, or current (the same question was answered; nothing sent). */
  outcome: "queued" | "current" | null;
  /** After accepting: the new draft clip. */
  shortId: string | null;
}

/** AI highlight suggestions for Shorts (F9.4, SHO-11, AI-D01…D08). */
export interface HighlightClient {
  getHighlightApi(): Promise<HighlightSettingsDto>;
  /** Checks the API with one short question, then saves it. key: null keeps the saved one, "" removes it. A host other than this PC needs allowRemote (URL_BLOCKED). */
  setHighlightApi(url: string, model: string, key: string | null, allowRemote: boolean, privateRouting: boolean): Promise<HighlightSettingsDto>;
  clearHighlightApi(): Promise<HighlightSettingsDto>;
  /** The models the API offers. key: null uses the saved key for the saved address, "" sends none. Only the key goes out; Offline Mode blocks a remote host. */
  listChatModels(url: string, key: string | null): Promise<ChatModelDto[]>;
  listHighlights(itemId: string): Promise<ItemHighlightsDto>;
  /** Queues a run on one transcript; force asks again even when the same question was answered. */
  suggestHighlights(itemId: string, transcriptId: string, force: boolean): Promise<ItemHighlightsDto>;
  /** Accept: a draft clip (not rendered). Reject: never suggested again. */
  decideHighlight(id: string, accept: boolean): Promise<ItemHighlightsDto>;
}

export type BackendClient = LibraryClient & StatusClient & DataClient & DownloadClient & SessionClient & ModelClient & TranscriptClient & SuggestClient & ShortClient & HighlightClient;
