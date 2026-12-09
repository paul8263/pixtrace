import { invoke } from "@tauri-apps/api/core";
import { open, save } from "@tauri-apps/plugin-dialog";

export interface AppInfo {
  version: string;
  mode: "installed" | "portable";
  dataDir: string;
  logDir: string;
  webviewDataDir: string;
  settingsFile: string;
  protocolBase: string;
  lastWorkspace: string | null;
  warning: string | null;
  thumbCacheLimitMb: number;
  watchWorkspace: boolean;
}

export interface WorkspaceInfo {
  root: string;
  imageCount: number;
  dbPath: string;
  schemaVersion: number;
  scannedAt: number;
  warning: string | null;
}

export interface RecentWorkspace {
  path: string;
  lastOpened: number;
  pinned: boolean;
  exists: boolean;
}

export interface WordFrequency {
  term: string;
  count: number;
}

export type TagMode = "any" | "all";

export interface TagInfo {
  id: number;
  name: string;
  color: string;
  count: number;
  sortOrder: number;
}

export interface TagRef {
  id: number;
  name: string;
  color: string;
}

export interface AlbumInfo {
  id: number;
  name: string;
  count: number;
  coverId: number | null;
  sortOrder: number;
  createdAt: number;
  updatedAt: number;
}

export type SavedQueryKind = "search" | "smart_album";

export interface SavedQueryInfo {
  id: number;
  name: string;
  kind: SavedQueryKind;
  params: SearchParams;
  color: string | null;
  pinned: boolean;
  sortOrder: number;
  createdAt: number;
  updatedAt: number;
}

export interface OrganizeOverview {
  tags: TagInfo[];
  albums: AlbumInfo[];
  savedQueries: SavedQueryInfo[];
  favoriteCount: number;
}

export interface ImageOrganize {
  tags: TagRef[];
  favorite: boolean;
  albumIds: number[];
}


export interface FingerprintProgress {
  running: boolean;
  phase: string;
  total: number;
  done: number;
  failed: number;
  canceled: boolean;
}

export interface FingerprintSummary {
  totalImages: number;
  fingerprinted: number;
  missing: number;
  exactGroups: number;
  variantGroups: number;
  reclaimableBytes: number;
  running: boolean;
}

export interface DuplicateItem {
  id: number;
  relPath: string;
  fileSize: number;
  mtimeNs: number;
  width: number | null;
  height: number | null;
  stars: number | null;
  modelName: string | null;
  parseStatus: string;
  dhash: string | null;
  distance: number | null;
}

export interface DuplicateGroup {
  kind: "exact" | "similar" | "variant";
  key: string;
  count: number;
  totalBytes: number;
  reclaimableBytes: number;
  keepId: number;
  items: DuplicateItem[];
}

export interface DuplicatePage {
  items: DuplicateGroup[];
  total: number;
}

export type BatchTarget =
  | { mode: "ids"; ids: number[] }
  | { mode: "query"; params: SearchParams; excludeIds: number[] };

export interface BatchProgress {
  running: boolean;
  phase: string;
  total: number;
  done: number;
  failed: number;
  canceled: boolean;
}

export interface BatchFailure {
  id: number;
  relPath: string;
  error: string;
}

export interface BatchResult {
  applied: number;
  failed: BatchFailure[];
  canceled: boolean;
  undoAvailable: boolean;
  label: string;
}

export interface RenamePreviewItem {
  id: number;
  relPath: string;
  newRelPath: string;
  conflict: boolean;
  error: string | null;
}

export interface RenamePreview {
  total: number;
  conflicts: number;
  items: RenamePreviewItem[];
}

export interface CacheStats {
  thumbCount: number;
  thumbBytes: number;
  dbBytes: number;
  limitBytes: number;
}

export interface DeleteFailure {
  id: number;
  relPath: string;
  error: string;
}

export interface DeleteResult {
  deleted: number;
  failed: DeleteFailure[];
}

export interface ImageSummary {
  id: number;
  relPath: string;
  fileSize: number;
  mtimeNs: number;
  width: number | null;
  height: number | null;
  parseStatus: string;
  modelName: string | null;
  stars: number | null;
  seed: number | null;
}

export interface ImagePage {
  items: ImageSummary[];
  total: number;
  warnings: string[];
  nextCursor?: SearchCursor | null;
}

export interface SearchCursor {
  relPath: string;
  mtimeNs: number;
  stars: number;
}

export type SortKey = "relevance" | "mtime" | "path" | "rating";

export interface SearchParams {
  query?: string;
  model?: string | null;
  sampler?: string | null;
  hasWorkflow?: boolean;
  rating?: number | null;
  minRating?: number | null;
  unrated?: boolean;
  promptHash?: string | null;
  loras?: string[];
  formats?: string[];
  parseStatuses?: string[];
  dateFrom?: string | null;
  dateTo?: string | null;
  widthMin?: number | null;
  widthMax?: number | null;
  heightMin?: number | null;
  heightMax?: number | null;
  stepsMin?: number | null;
  stepsMax?: number | null;
  cfgMin?: number | null;
  cfgMax?: number | null;
  tagIds?: number[];
  tagMode?: TagMode;
  favorite?: boolean;
  albumId?: number | null;
  countTotal?: boolean;
  sort?: SortKey;
  offset?: number;
  limit?: number;
  cursor?: SearchCursor | null;
}

export interface FilterOptions {
  models: string[];
  samplers: string[];
  loras: string[];
  formats: string[];
  parseStatuses: string[];
  unrated: number;
  starsExact: number[];
  starsMin: number[];
}

export interface RatingResult {
  id: number;
  relPath: string;
  stars: number | null;
  updatedAt: number;
}

export type GroupSort = "count" | "recent";

export interface GroupParams {
  sort?: GroupSort;
  multiSeed?: boolean;
  offset?: number;
  limit?: number;
}

export interface PromptGroup {
  promptHash: string;
  count: number;
  seedCount: number;
  coverId: number;
  sample: string;
  latestMtimeNs: number;
}

export interface GroupPage {
  items: PromptGroup[];
  total: number;
}

export interface PromptToken {
  start: number;
  end: number;
  text: string;
  term: string;
}

export interface ImageDetail {
  id: number;
  relPath: string;
  fileSize: number;
  mtimeNs: number;
  width: number | null;
  height: number | null;
  format: string;
  metadataSource: string | null;
  parseStatus: string;
  parseError: string | null;
  positivePrompt: string | null;
  negativePrompt: string | null;
  positiveTokens: PromptToken[];
  negativeTokens: PromptToken[];
  positiveTokensTruncated: boolean;
  negativeTokensTruncated: boolean;
  modelName: string | null;
  loras: string | null;
  sampler: string | null;
  steps: number | null;
  cfg: number | null;
  seed: number | null;
  hasPromptJson: boolean;
  hasWorkflowJson: boolean;
  hasRawText: boolean;
  indexedAt: number | null;
  stars: number | null;
  tags: TagRef[];
  favorite: boolean;
  albumIds: number[];
}

export interface CompareDiffResult {
  key: string;
  width: number;
  height: number;
  diffRatio: number;
  identical: boolean;
  aspectMismatch: boolean;
  cached: boolean;
}

export interface StatsRatingBucket {
  stars: number;
  count: number;
}

export interface StatsGroup {
  name: string;
  count: number;
  averageRating: number | null;
  bytes: number;
}

export interface StatsDateBucket {
  date: string;
  count: number;
}

export interface StatsBucket {
  label: string;
  count: number;
  averageRating: number | null;
  filter: string;
}

export interface StatsOverview {
  totalImages: number;
  ratedImages: number;
  unratedImages: number;
  averageRating: number | null;
  totalBytes: number;
  ratingDistribution: StatsRatingBucket[];
  parseStatuses: StatsGroup[];
  models: StatsGroup[];
  samplers: StatsGroup[];
  formats: StatsGroup[];
  dates: StatsDateBucket[];
  steps: StatsBucket[];
  cfg: StatsBucket[];
  seeds: StatsBucket[];
}

export interface PromptTermInsight {
  term: string;
  count: number;
  ratedCount: number;
  averageRating: number | null;
  bayesianRating: number | null;
}

export interface PromptTermAnalysisResult {
  items: PromptTermInsight[];
  hiddenCount: number;
}

export interface ImageAsset {
  kind: string;
  text: string | null;
}

export interface ExportProgress {
  running: boolean;
  total: number;
  done: number;
  failed: number;
  phase: string;
  current: string | null;
}

export interface ExportFailure {
  id: number;
  relPath: string;
  error: string;
}

export interface ExportResult {
  exported: number;
  failed: ExportFailure[];
  canceled: boolean;
  outputDir: string;
  metadataFile: string | null;
}

export interface IndexProgress {
  running: boolean;
  total: number;
  done: number;
  failed: number;
  phase: string;
}

export type AssetKind = "prompt" | "workflow" | "raw";

export const getAppInfo = () => invoke<AppInfo>("get_app_info");

export const getRecentWorkspaces = () =>
  invoke<RecentWorkspace[]>("get_recent_workspaces");

export const removeRecentWorkspace = (path: string) =>
  invoke<RecentWorkspace[]>("remove_recent_workspace", { path });

export const setRecentWorkspacePinned = (path: string, pinned: boolean) =>
  invoke<RecentWorkspace[]>("set_recent_workspace_pinned", { path, pinned });

export const getWorkspaceState = () =>
  invoke<WorkspaceInfo | null>("get_workspace_state");

export const openWorkspace = (path: string) =>
  invoke<WorkspaceInfo>("open_workspace", { path });

export const rescanWorkspace = () => invoke<WorkspaceInfo>("rescan_workspace");

export const rebuildIndex = () => invoke<void>("rebuild_index");

export const getCacheStats = () => invoke<CacheStats>("get_cache_stats");

export const clearCache = () => invoke<CacheStats>("clear_cache");

export const setCacheLimit = (limitMb: number) =>
  invoke<CacheStats>("set_cache_limit", { limitMb });

export const setWatchEnabled = (enabled: boolean) =>
  invoke<boolean>("set_watch_enabled", { enabled });

export const deleteImages = (ids: number[], permanent: boolean) =>
  invoke<DeleteResult>("delete_images", { ids, permanent });

export const searchImages = (params: SearchParams = {}) =>
  invoke<ImagePage>("search_images", { params });

export const listImageIds = (params: SearchParams = {}) =>
  invoke<number[]>("list_image_ids", { params });

export const getFilterOptions = () =>
  invoke<FilterOptions>("get_filter_options");

export const listPromptGroups = (params: GroupParams = {}) =>
  invoke<GroupPage>("list_prompt_groups", { params });

export const expandPromptTerms = (terms: string[]) =>
  invoke<string[]>("expand_prompt_terms", { terms });

export const suggestPromptTerms = (prefix: string, limit = 8) =>
  invoke<WordFrequency[]>("suggest_prompt_terms", { prefix, limit });


export const startFingerprintScan = (force = false) =>
  invoke<boolean>("start_fingerprint_scan", { force });

export const cancelFingerprintScan = () =>
  invoke<void>("cancel_fingerprint_scan");

export const getFingerprintProgress = () =>
  invoke<FingerprintProgress>("get_fingerprint_progress");

export const getFingerprintSummary = () =>
  invoke<FingerprintSummary>("get_fingerprint_summary");

export const listExactDuplicateGroups = (offset = 0, limit = 20) =>
  invoke<DuplicatePage>("list_exact_duplicate_groups", { offset, limit });

export const listSimilarDuplicateGroups = (
  threshold = 6,
  offset = 0,
  limit = 20,
) =>
  invoke<DuplicatePage>("list_similar_duplicate_groups", {
    threshold,
    offset,
    limit,
  });

export const listPromptVariantGroups = (offset = 0, limit = 20) =>
  invoke<DuplicatePage>("list_prompt_variant_groups", { offset, limit });

export const findSimilarImages = (
  imageId: number,
  threshold = 6,
  limit = 100,
) =>
  invoke<DuplicateItem[]>("find_similar_images", {
    imageId,
    threshold,
    limit,
  });

export const getOrganizeOverview = () =>
  invoke<OrganizeOverview>("get_organize_overview");

export const getImageOrganize = (id: number) =>
  invoke<ImageOrganize>("get_image_organize", { id });

export const createTag = (name: string, color: string) =>
  invoke<OrganizeOverview>("create_tag", { name, color });

export const updateTag = (id: number, name: string, color: string) =>
  invoke<OrganizeOverview>("update_tag", { id, name, color });

export const deleteTag = (id: number) =>
  invoke<OrganizeOverview>("delete_tag", { id });

export const setImageTags = (
  ids: number[],
  addTagIds: number[],
  removeTagIds: number[],
) =>
  invoke<OrganizeOverview>("set_image_tags", {
    ids,
    addTagIds,
    removeTagIds,
  });

export const setFavorite = (ids: number[], favorite: boolean) =>
  invoke<OrganizeOverview>("set_favorite", { ids, favorite });

export const createAlbum = (name: string) =>
  invoke<OrganizeOverview>("create_album", { name });

export const updateAlbum = (id: number, name: string) =>
  invoke<OrganizeOverview>("update_album", { id, name });

export const deleteAlbum = (id: number) =>
  invoke<OrganizeOverview>("delete_album", { id });

export const addImagesToAlbum = (ids: number[], albumId: number) =>
  invoke<OrganizeOverview>("add_images_to_album", { ids, albumId });

export const removeImagesFromAlbum = (ids: number[], albumId: number) =>
  invoke<OrganizeOverview>("remove_images_from_album", { ids, albumId });

export const createSavedQuery = (
  name: string,
  kind: SavedQueryKind,
  params: SearchParams,
  color: string | null,
  pinned: boolean,
) =>
  invoke<OrganizeOverview>("create_saved_query", {
    name,
    kind,
    params,
    color,
    pinned,
  });

export const updateSavedQuery = (
  id: number,
  name: string,
  params: SearchParams,
  color: string | null,
  pinned: boolean,
) =>
  invoke<OrganizeOverview>("update_saved_query", {
    id,
    name,
    params,
    color,
    pinned,
  });

export const deleteSavedQuery = (id: number) =>
  invoke<OrganizeOverview>("delete_saved_query", { id });

export const batchSetRating = (target: BatchTarget, stars: number | null) =>
  invoke<BatchResult>("batch_set_rating", { target, stars });

export const batchSetTags = (
  target: BatchTarget,
  addTagIds: number[],
  removeTagIds: number[],
) =>
  invoke<BatchResult>("batch_set_tags", {
    target,
    addTagIds,
    removeTagIds,
  });

export const batchSetFavorite = (target: BatchTarget, favorite: boolean) =>
  invoke<BatchResult>("batch_set_favorite", { target, favorite });

export const batchAddToAlbum = (target: BatchTarget, albumId: number) =>
  invoke<BatchResult>("batch_add_to_album", { target, albumId });

export const batchRemoveFromAlbum = (target: BatchTarget, albumId: number) =>
  invoke<BatchResult>("batch_remove_from_album", { target, albumId });

export const batchDelete = (target: BatchTarget, permanent: boolean) =>
  invoke<BatchResult>("batch_delete", { target, permanent });

export const batchMove = (
  target: BatchTarget,
  destination: string,
  preserveRelative: boolean,
) =>
  invoke<BatchResult>("batch_move", {
    target,
    destination,
    preserveRelative,
  });

export const previewBatchRename = (target: BatchTarget, template: string) =>
  invoke<RenamePreview>("preview_batch_rename", { target, template });

export const batchRename = (target: BatchTarget, template: string) =>
  invoke<BatchResult>("batch_rename", { target, template });

export const undoLastBatch = () => invoke<BatchResult>("undo_last_batch");

export const cancelBatch = () => invoke<void>("cancel_batch");

export const getBatchProgress = () =>
  invoke<BatchProgress>("get_batch_progress");

export const setRating = (id: number, stars: number) =>
  invoke<RatingResult>("set_rating", { id, stars });

export const clearRating = (id: number) =>
  invoke<RatingResult>("clear_rating", { id });

export const getImageDetail = (id: number) =>
  invoke<ImageDetail>("get_image_detail", { id });

export const getCompareDiff = (aId: number, bId: number) =>
  invoke<CompareDiffResult>("get_compare_diff", { aId, bId });

export const getStatsOverview = () =>
  invoke<StatsOverview>("get_stats_overview");

export const getPromptTermAnalysis = (options: {
  limit?: number;
  minCount?: number;
  stopWords?: string[];
  includeRatings?: boolean;
  priorWeight?: number;
} = {}) =>
  invoke<PromptTermAnalysisResult>("get_prompt_term_analysis", {
    limit: options.limit,
    minCount: options.minCount,
    stopWords: options.stopWords,
    includeRatings: options.includeRatings,
    priorWeight: options.priorWeight,
  });

export const getImageAsset = (id: number, kind: AssetKind) =>
  invoke<ImageAsset>("get_image_asset", { id, kind });

export const getIndexProgress = () =>
  invoke<IndexProgress>("get_index_progress");

export const cancelIndexing = () => invoke<void>("cancel_indexing");

export const exportImages = (
  ids: number[],
  outputDir: string,
  scalePercent: number,
  includeMetadata: boolean,
  metadataFormat: string,
) =>
  invoke<ExportResult>("export_images", {
    ids,
    outputDir,
    scalePercent,
    includeMetadata,
    metadataFormat,
  });

export const exportImagesTarget = (
  target: BatchTarget,
  outputDir: string,
  scalePercent: number,
  includeMetadata: boolean,
  metadataFormat: string,
) =>
  invoke<ExportResult>("export_images_target", {
    target,
    outputDir,
    scalePercent,
    includeMetadata,
    metadataFormat,
  });

export const exportMetadata = (
  ids: number[],
  outputPath: string,
  format: "json" | "csv",
) => invoke<string>("export_metadata", { ids, outputPath, format });

export const exportMetadataTarget = (
  target: BatchTarget,
  outputPath: string,
  format: "json" | "csv",
) => invoke<string>("export_metadata_target", { target, outputPath, format });

export const copyText = (text: string) => invoke<void>("copy_text", { text });

export const copyImage = (id: number) => invoke<void>("copy_image", { id });

export const revealImage = (id: number) => invoke<void>("reveal_image", { id });

export const exportContactSheet = (
  ids: number[],
  outputPath: string,
  columns: number,
  cellSize: number,
) =>
  invoke<string>("export_contact_sheet", {
    ids,
    outputPath,
    columns,
    cellSize,
  });

export const cancelExport = () => invoke<void>("cancel_export");

export async function pickExportDirectory(): Promise<string | null> {
  const selected = await open({
    directory: true,
    multiple: false,
    title: "选择导出目录",
  });
  return typeof selected === "string" ? selected : null;
}

export async function pickSaveFile(
  defaultPath: string,
  filters: { name: string; extensions: string[] }[],
): Promise<string | null> {
  const selected = await save({ defaultPath, filters });
  return typeof selected === "string" ? selected : null;
}

export async function pickDirectory(): Promise<string | null> {
  const selected = await open({
    directory: true,
    multiple: false,
    title: "选择工作目录",
  });
  return typeof selected === "string" ? selected : null;
}

export function imageUrl(base: string, image: ImageSummary): string {
  return `${base}/image/${image.id}?v=${image.mtimeNs}`;
}

export function diffUrl(base: string, key: string): string {
  return `${base}/diff/${key}`;
}

export function thumbUrlFor(
  base: string,
  id: number,
  mtimeNs: number,
  size = 320,
  cacheEpoch = 0,
): string {
  const epoch = cacheEpoch > 0 ? `&c=${cacheEpoch}` : "";
  return `${base}/thumb/${id}?v=${mtimeNs}&size=${size}${epoch}`;
}

export function thumbUrl(
  base: string,
  image: ImageSummary,
  size = 320,
  cacheEpoch = 0,
): string {
  return thumbUrlFor(base, image.id, image.mtimeNs, size, cacheEpoch);
}

export function testImageUrl(base: string): string {
  return `${base}/test`;
}

export function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  const units = ["KB", "MB", "GB", "TB"];
  let value = bytes / 1024;
  let index = 0;
  while (value >= 1024 && index < units.length - 1) {
    value /= 1024;
    index += 1;
  }
  return `${value.toFixed(value >= 10 ? 0 : 1)} ${units[index]}`;
}
