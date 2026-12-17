import { listen } from "@tauri-apps/api/event";
import { defineStore } from "pinia";
import { computed, ref, shallowReactive } from "vue";
import {
  clearRating as invokeClearRating,
  getFilterOptions,
  getImageDetail,
  listImageIds,
  searchImages,
  setRating as invokeSetRating,
  type FilterOptions,
  type ImageDetail,
  type ImageSummary,
  type IndexProgress,
  type PromptGroup,
  type BatchTarget,
  type SavedQueryInfo,
  type SearchParams,
  type SearchCursor,
  type SortKey,
  type TagMode,
} from "@/api/backend";
import { addQueryTerm, type AddTermAction } from "@/utils/searchQuery";
import { loadWorkspaceState, saveWorkspaceState } from "@/utils/workspaceState";
import { useBatchStore } from "./batch";
import { useCompareStore } from "./compare";
import { useGroupsStore } from "./groups";
import { useSelectionStore } from "./selection";


const PAGE_SIZE = 200;
const QUERY_DELAY = 280;
const HISTORY_LIMIT = 20;
const HISTORY_KEY_PREFIX = "pixtrace.searchHistory:";

export type RatingMode = "min" | "exact";
export type LibraryViewMode =
  | "grid"
  | "groups"
  | "promptAnalysis"
  | "duplicates"
  | "stats";

export interface StatsFilter {
  term?: string;
  model?: string;
  sampler?: string;
  formats?: string[];
  parseStatuses?: string[];
  rating?: number;
  unrated?: boolean;
}
export type DeleteTarget =
  | { kind: "image"; image: ImageSummary; fromCompare?: boolean }
  | { kind: "selection"; keepLabel?: string };

const emptyFilterOptions = (): FilterOptions => ({
  models: [],
  samplers: [],
  loras: [],
  formats: [],
  parseStatuses: [],
  unrated: 0,
  starsExact: [0, 0, 0, 0, 0],
  starsMin: [0, 0, 0, 0, 0],
});

export const useLibraryStore = defineStore("library", () => {
  // 页面数组只做浅层响应式：图片对象数量大，深代理的内存/GC 成本很高。
  const pages = shallowReactive(new Map<number, ImageSummary[]>());
  const pageCursors = new Map<number, SearchCursor>();
  const imageLocations = new Map<number, { pageIndex: number; index: number }>();
  const loadingPages = new Set<string>();
  const total = ref(0);
  const loaded = ref(false);
  const generation = ref(0);
  const revision = ref(0);
  const error = ref<string | null>(null);
  const activeIndex = ref<number | null>(null);
  const directItem = ref<ImageSummary | null>(null);
  const initialized = ref(false);
  const contextMenu = ref<{
    image: ImageSummary;
    index: number;
    x: number;
    y: number;
  } | null>(null);
  const deleteTarget = ref<DeleteTarget | null>(null);
  const deleting = ref(false);
  const deleteError = ref<string | null>(null);
  const deleteNotice = ref<string | null>(null);
  const selection = useSelectionStore();

  const query = ref("");
  const searchPending = ref(false);
  const model = ref<string | null>(null);
  const sampler = ref<string | null>(null);
  const hasWorkflow = ref(false);
  const rating = ref<number | null>(null);
  const ratingMode = ref<RatingMode>("min");
  const unrated = ref(false);
  const sort = ref<SortKey>("relevance");
  const promptHash = ref<string | null>(null);
  const loras = ref<string[]>([]);
  const formats = ref<string[]>([]);
  const parseStatuses = ref<string[]>([]);
  const dateFrom = ref<string | null>(null);
  const dateTo = ref<string | null>(null);
  const widthMin = ref<number | null>(null);
  const widthMax = ref<number | null>(null);
  const heightMin = ref<number | null>(null);
  const heightMax = ref<number | null>(null);
  const stepsMin = ref<number | null>(null);
  const stepsMax = ref<number | null>(null);
  const cfgMin = ref<number | null>(null);
  const cfgMax = ref<number | null>(null);
  const tagIds = ref<number[]>([]);
  const tagMode = ref<TagMode>("any");
  const favoriteOnly = ref(false);
  const albumId = ref<number | null>(null);
  const activeSavedQueryId = ref<number | null>(null);
  const searchHistory = ref<SearchParams[]>([]);
  const searchWarnings = ref<string[]>([]);
  const actionNotice = ref<string | null>(null);
  const workspaceRoot = ref<string | null>(null);
  const viewMode = ref<LibraryViewMode>("grid");
  const filterOptions = ref<FilterOptions>(emptyFilterOptions());
  const activeGroup = ref<PromptGroup | null>(null);

  // 统计面板与筛选结果互相跳转的会话状态
  const statsGridParams = ref<SearchParams | null>(null);
  const statsGridCount = ref<number | null>(null);
  const statsLastFilter = ref<StatsFilter | null>(null);
  const statsAppliedKey = ref<string | null>(null);
  const statsScrollTop = ref(0);

  // 提示词分析 → 网格 → 返回提示词分析的会话状态
  const promptAnalysisReturn = ref(false);
  const promptAnalysisTab = ref<"cloud" | "insights">("cloud");
  const promptAnalysisSort = ref<"count" | "average" | "bayesian">("bayesian");

  let queryTimer: ReturnType<typeof setTimeout> | null = null;
  let persistTimer: ReturnType<typeof setTimeout> | null = null;

  function loadSearchHistory(root: string | null): SearchParams[] {
    if (!root) return [];
    try {
      const parsed = JSON.parse(
        localStorage.getItem(`${HISTORY_KEY_PREFIX}${root}`) ?? "[]",
      );
      return Array.isArray(parsed)
        ? parsed.filter(
            (entry): entry is SearchParams =>
              Boolean(entry) && typeof entry === "object",
          )
        : [];
    } catch {
      return [];
    }
  }

  function persistSearchHistory() {
    if (!workspaceRoot.value) return;
    try {
      localStorage.setItem(
        `${HISTORY_KEY_PREFIX}${workspaceRoot.value}`,
        JSON.stringify(searchHistory.value),
      );
    } catch {
      // Search history is optional.
    }
  }

  function currentFilterFields() {
    return {
      query: query.value,
      model: model.value,
      sampler: sampler.value,
      hasWorkflow: hasWorkflow.value,
      rating: ratingMode.value === "exact" ? rating.value : null,
      minRating: ratingMode.value === "min" ? rating.value : null,
      unrated: unrated.value,
      promptHash: promptHash.value,
      loras: [...loras.value],
      formats: [...formats.value],
      parseStatuses: [...parseStatuses.value],
      dateFrom: dateFrom.value,
      dateTo: dateTo.value,
      widthMin: widthMin.value,
      widthMax: widthMax.value,
      heightMin: heightMin.value,
      heightMax: heightMax.value,
      stepsMin: stepsMin.value,
      stepsMax: stepsMax.value,
      cfgMin: cfgMin.value,
      cfgMax: cfgMax.value,
      tagIds: [...tagIds.value],
      tagMode: tagMode.value,
      favorite: favoriteOnly.value,
      albumId: albumId.value,
    };
  }

  function currentSearchSnapshot(): SearchParams {
    return {
      ...currentFilterFields(),
      sort: sort.value,
    };
  }

  function currentFilterKey(): string {
    return JSON.stringify(currentFilterFields());
  }

  function clearStatsSession() {
    statsGridParams.value = null;
    statsGridCount.value = null;
    statsLastFilter.value = null;
    statsAppliedKey.value = null;
    statsScrollTop.value = 0;
  }

  function setStatsScrollTop(value: number) {
    statsScrollTop.value = Number.isFinite(value) ? Math.max(0, value) : 0;
  }

  function resetPromptAnalysisSession() {
    promptAnalysisReturn.value = false;
    promptAnalysisTab.value = "cloud";
    promptAnalysisSort.value = "bayesian";
  }

  function recordSearchHistory() {
    if (!workspaceRoot.value) return;
    if (!query.value.trim() && !hasFilters.value) return;
    const snapshot = currentSearchSnapshot();
    const key = JSON.stringify(snapshot);
    searchHistory.value = [
      snapshot,
      ...searchHistory.value.filter(
        (entry) => JSON.stringify(entry) !== key,
      ),
    ].slice(0, HISTORY_LIMIT);
    persistSearchHistory();
  }

  function hydrateSearchParams(params: SearchParams, savedQueryId: number | null) {
    cancelQueryTimer();
    searchPending.value = false;
    clearStatsSession();
    promptAnalysisReturn.value = false;
    query.value = params.query ?? "";
    model.value = params.model ?? null;
    sampler.value = params.sampler ?? null;
    hasWorkflow.value = params.hasWorkflow === true;
    rating.value =
      typeof params.rating === "number"
        ? params.rating
        : typeof params.minRating === "number"
          ? params.minRating
          : null;
    ratingMode.value =
      typeof params.rating === "number" ? "exact" : "min";
    unrated.value = params.unrated === true;
    promptHash.value = params.promptHash ?? null;
    loras.value = Array.isArray(params.loras) ? [...params.loras] : [];
    formats.value = Array.isArray(params.formats) ? [...params.formats] : [];
    parseStatuses.value = Array.isArray(params.parseStatuses)
      ? [...params.parseStatuses]
      : [];
    dateFrom.value = params.dateFrom ?? null;
    dateTo.value = params.dateTo ?? null;
    widthMin.value = params.widthMin ?? null;
    widthMax.value = params.widthMax ?? null;
    heightMin.value = params.heightMin ?? null;
    heightMax.value = params.heightMax ?? null;
    stepsMin.value = params.stepsMin ?? null;
    stepsMax.value = params.stepsMax ?? null;
    cfgMin.value = params.cfgMin ?? null;
    cfgMax.value = params.cfgMax ?? null;
    tagIds.value = Array.isArray(params.tagIds) ? [...params.tagIds] : [];
    tagMode.value = params.tagMode === "all" ? "all" : "any";
    favoriteOnly.value = params.favorite === true;
    albumId.value = typeof params.albumId === "number" ? params.albumId : null;
    activeSavedQueryId.value = savedQueryId;
    if (
      params.sort === "relevance" ||
      params.sort === "mtime" ||
      params.sort === "path" ||
      params.sort === "rating"
    ) {
      sort.value = params.sort;
    }
    viewMode.value = "grid";
    persistWorkspaceState();
    void reset();
  }

  function applySavedQuery(saved: SavedQueryInfo) {
    hydrateSearchParams(saved.params ?? {}, saved.id);
  }

  function applySearchHistoryEntry(params: SearchParams) {
    hydrateSearchParams(params, null);
  }

  function clearSearchHistory() {
    searchHistory.value = [];
    persistSearchHistory();
  }

  const hasFilters = computed(
    () =>
      Boolean(model.value) ||
      Boolean(sampler.value) ||
      hasWorkflow.value ||
      rating.value !== null ||
      unrated.value ||
      loras.value.length > 0 ||
      formats.value.length > 0 ||
      parseStatuses.value.length > 0 ||
      dateFrom.value !== null ||
      dateTo.value !== null ||
      widthMin.value !== null ||
      widthMax.value !== null ||
      heightMin.value !== null ||
      heightMax.value !== null ||
      stepsMin.value !== null ||
      stepsMax.value !== null ||
      cfgMin.value !== null ||
      cfgMax.value !== null ||
      tagIds.value.length > 0 ||
      favoriteOnly.value ||
      albumId.value !== null,
  );

  const isSearching = computed(
    () => query.value.trim().length > 0 || hasFilters.value,
  );

  const isStatsDrilldown = computed(
    () =>
      viewMode.value === "grid" &&
      statsAppliedKey.value !== null &&
      statsAppliedKey.value === currentFilterKey(),
  );

  const canReturnToPromptAnalysis = computed(
    () => viewMode.value === "grid" && promptAnalysisReturn.value,
  );

  const activeItem = computed(() => {
    if (directItem.value) return directItem.value;
    return activeIndex.value === null ? null : itemAt(activeIndex.value);
  });

  const detailOpen = computed(
    () => activeIndex.value !== null || directItem.value !== null,
  );

  const deleteCount = computed(() => {
    if (deleteTarget.value?.kind === "selection") return selection.count;
    return deleteTarget.value ? 1 : 0;
  });

  const deleteLabel = computed(() => {
    if (deleteTarget.value?.kind === "image") {
      return deleteTarget.value.image.relPath;
    }
    if (deleteTarget.value?.kind === "selection") {
      return `选中的 ${deleteCount.value.toLocaleString()} 张图片`;
    }
    return "";
  });

  const deleteKeepLabel = computed(() =>
    deleteTarget.value?.kind === "selection"
      ? (deleteTarget.value.keepLabel ?? null)
      : null,
  );

  function itemAt(index: number): ImageSummary | undefined {
    const page = pages.get(Math.floor(index / PAGE_SIZE));
    return page?.[index % PAGE_SIZE];
  }

  function clearPages() {
    pages.clear();
    pageCursors.clear();
    imageLocations.clear();
  }

  function findImage(id: number): ImageSummary | undefined {
    const location = imageLocations.get(id);
    if (!location) return undefined;
    return pages.get(location.pageIndex)?.[location.index];
  }

  function updateImageStars(id: number, stars: number | null) {
    const location = imageLocations.get(id);
    if (location) {
      const page = pages.get(location.pageIndex);
      if (page?.[location.index]) {
        const next = page.slice();
        next[location.index] = { ...page[location.index], stars };
        pages.set(location.pageIndex, next);
      }
    } else {
      for (const [pageIndex, page] of pages) {
        const index = page.findIndex((item) => item.id === id);
        if (index >= 0) {
          const next = page.slice();
          next[index] = { ...page[index], stars };
          pages.set(pageIndex, next);
          imageLocations.set(id, { pageIndex, index });
          break;
        }
      }
    }
    if (directItem.value?.id === id) {
      directItem.value = { ...directItem.value, stars };
    }
  }

  function currentParams(
    offset = 0,
    limit = PAGE_SIZE,
  ): SearchParams {
    return {
      ...currentFilterFields(),
      countTotal: offset === 0,
      sort: sort.value,
      offset,
      limit,
    };
  }

  async function loadPage(pageIndex: number) {
    const current = generation.value;
    const key = `${current}:${pageIndex}`;
    if (pages.has(pageIndex) || loadingPages.has(key)) return;
    loadingPages.add(key);
    try {
      const cursor =
        pageIndex > 0 && sort.value !== "relevance"
          ? pageCursors.get(pageIndex)
          : undefined;
      const params = currentParams(pageIndex * PAGE_SIZE, PAGE_SIZE);
      if (cursor) {
        params.offset = 0;
        params.cursor = cursor;
        params.countTotal = false;
      }
      const page = await searchImages(params);
      if (current !== generation.value) return;
      pages.set(pageIndex, page.items);
      page.items.forEach((item, index) => {
        imageLocations.set(item.id, { pageIndex, index });
      });
      if (sort.value !== "relevance" && page.nextCursor) {
        pageCursors.set(pageIndex + 1, page.nextCursor);
      }
      if (pageIndex === 0) {
        searchWarnings.value = page.warnings;
        total.value = page.total;
        selection.setTotal(page.total);
      }
      loaded.value = true;
    } catch (cause) {
      if (current === generation.value) {
        error.value = String(cause);
        loaded.value = true;
      }
    } finally {
      loadingPages.delete(key);
    }
  }

  function ensureRange(start: number, end: number) {
    if (total.value === 0 && !pages.has(0)) {
      void loadPage(0);
      return;
    }
    const first = Math.max(0, Math.floor(start / PAGE_SIZE));
    const last = Math.floor(Math.max(start, end) / PAGE_SIZE);
    for (let page = first; page <= last; page += 1) {
      void loadPage(page);
    }
  }

  function ensurePageFor(index: number) {
    return loadPage(Math.floor(index / PAGE_SIZE));
  }

  function persistWorkspaceState() {
    if (!workspaceRoot.value) return;
    const { favorite, ...fields } = currentFilterFields();
    saveWorkspaceState(workspaceRoot.value, {
      ...fields,
      rating: rating.value,
      sort: sort.value,
      ratingMode: ratingMode.value,
      favoriteOnly: favorite,
      activeSavedQueryId: activeSavedQueryId.value,
    });
  }

  function schedulePersistWorkspaceState() {
    if (persistTimer !== null) clearTimeout(persistTimer);
    persistTimer = setTimeout(() => {
      persistTimer = null;
      persistWorkspaceState();
    }, 300);
  }

  function cancelPersistTimer() {
    if (persistTimer !== null) {
      clearTimeout(persistTimer);
      persistTimer = null;
    }
  }

  function applyWorkspaceState(root: string) {
    workspaceRoot.value = root;
    const state = loadWorkspaceState(root);
    if (typeof state.query === "string") query.value = state.query;
    if (
      state.sort === "relevance" ||
      state.sort === "mtime" ||
      state.sort === "path" ||
      state.sort === "rating"
    ) {
      sort.value = state.sort;
    }
    model.value = typeof state.model === "string" ? state.model : null;
    sampler.value = typeof state.sampler === "string" ? state.sampler : null;
    hasWorkflow.value = state.hasWorkflow === true;
    rating.value =
      typeof state.rating === "number" && state.rating >= 1 && state.rating <= 5
        ? state.rating
        : null;
    ratingMode.value = state.ratingMode === "exact" ? "exact" : "min";
    unrated.value = state.unrated === true;
    loras.value = Array.isArray(state.loras) ? [...state.loras] : [];
    formats.value = Array.isArray(state.formats) ? [...state.formats] : [];
    parseStatuses.value = Array.isArray(state.parseStatuses)
      ? [...state.parseStatuses]
      : [];
    dateFrom.value =
      typeof state.dateFrom === "string" ? state.dateFrom : null;
    dateTo.value = typeof state.dateTo === "string" ? state.dateTo : null;
    widthMin.value =
      typeof state.widthMin === "number" ? state.widthMin : null;
    widthMax.value =
      typeof state.widthMax === "number" ? state.widthMax : null;
    heightMin.value =
      typeof state.heightMin === "number" ? state.heightMin : null;
    heightMax.value =
      typeof state.heightMax === "number" ? state.heightMax : null;
    stepsMin.value =
      typeof state.stepsMin === "number" ? state.stepsMin : null;
    stepsMax.value =
      typeof state.stepsMax === "number" ? state.stepsMax : null;
    cfgMin.value = typeof state.cfgMin === "number" ? state.cfgMin : null;
    cfgMax.value = typeof state.cfgMax === "number" ? state.cfgMax : null;
    tagIds.value = Array.isArray(state.tagIds)
      ? state.tagIds.filter((id): id is number => Number.isFinite(id))
      : [];
    tagMode.value = state.tagMode === "all" ? "all" : "any";
    favoriteOnly.value = state.favoriteOnly === true;
    albumId.value =
      typeof state.albumId === "number" ? state.albumId : null;
    activeSavedQueryId.value =
      typeof state.activeSavedQueryId === "number"
        ? state.activeSavedQueryId
        : null;
    searchHistory.value = loadSearchHistory(root);
  }

  async function reset() {
    searchPending.value = false;
    generation.value += 1;
    clearPages();
    total.value = 0;
    loaded.value = false;
    activeIndex.value = null;
    directItem.value = null;
    error.value = null;
    contextMenu.value = null;
    searchWarnings.value = [];
    selection.clear();
    selection.setTotal(0);
    useCompareStore().clear();
    persistWorkspaceState();
    await loadPage(0);
  }

  async function resetWorkspace(root: string | null = null) {
    cancelQueryTimer();
    cancelPersistTimer();
    clearStatsSession();
    resetPromptAnalysisSession();
    query.value = "";
    searchPending.value = false;
    resetFilters();
    ratingMode.value = "min";
    searchHistory.value = [];
    viewMode.value = "grid";
    sort.value = "relevance";
    contextMenu.value = null;
    deleteTarget.value = null;
    deleteError.value = null;
    deleteNotice.value = null;
    actionNotice.value = null;
    workspaceRoot.value = root;
    if (root) applyWorkspaceState(root);
    await reset();
    await loadFilterOptions();
  }

  async function refresh() {
    generation.value += 1;
    clearPages();
    revision.value += 1;
    loaded.value = false;
    error.value = null;
    contextMenu.value = null;
    await Promise.all([loadPage(0), loadFilterOptions()]);
  }

  async function loadFilterOptions() {
    try {
      filterOptions.value = await getFilterOptions();
    } catch {
      // Keep the previous options when the workspace is not ready yet.
    }
  }

  function adjustFilterOptionsForRating(
    previous: number | null,
    next: number | null,
  ) {
    const options = filterOptions.value;
    const starsExact = [...options.starsExact];
    let unrated = options.unrated;
    if (previous !== null) {
      starsExact[previous - 1] = Math.max(0, starsExact[previous - 1] - 1);
    }
    if (next !== null) {
      starsExact[next - 1] += 1;
    }
    if (previous === null && next !== null) {
      unrated = Math.max(0, unrated - 1);
    } else if (previous !== null && next === null) {
      unrated += 1;
    }
    const starsMin = [0, 0, 0, 0, 0];
    let running = 0;
    for (let index = 4; index >= 0; index -= 1) {
      running += starsExact[index];
      starsMin[index] = running;
    }
    filterOptions.value = { ...options, starsExact, starsMin, unrated };
  }

  function cancelQueryTimer() {
    if (queryTimer !== null) {
      clearTimeout(queryTimer);
      queryTimer = null;
    }
  }

  function setQuery(value: string) {
    if (query.value === value) return;
    query.value = value;
    activeSavedQueryId.value = null;
    searchPending.value = false;
    if (viewMode.value === "promptAnalysis") {
      cancelQueryTimer();
      schedulePersistWorkspaceState();
      return;
    }
    viewMode.value = "grid";
    schedulePersistWorkspaceState();
    cancelQueryTimer();
    queryTimer = setTimeout(() => {
      queryTimer = null;
      void reset();
    }, QUERY_DELAY);
  }

  function addSearchTerm(text: string, exclude: boolean): AddTermAction {
    const result = addQueryTerm(query.value, text, exclude);
    if (result.action === "empty" || result.action === "exists") {
      return result.action;
    }
    query.value = result.query;
    activeSavedQueryId.value = null;
    cancelQueryTimer();
    searchPending.value = true;
    return result.action;
  }

  function applyQuery() {
    cancelQueryTimer();
    searchPending.value = false;
    recordSearchHistory();
    viewMode.value = "grid";
    void reset();
  }

  function applyPromptAnalysisQuery() {
    cancelQueryTimer();
    searchPending.value = false;
    recordSearchHistory();
    promptAnalysisReturn.value = true;
    viewMode.value = "grid";
    void reset();
  }

  function applyStatsFilter(filter: StatsFilter) {
    cancelQueryTimer();
    promptAnalysisReturn.value = false;
    if (
      statsGridParams.value === null &&
      viewMode.value === "grid" &&
      (isSearching.value || promptHash.value !== null)
    ) {
      statsGridParams.value = currentSearchSnapshot();
      statsGridCount.value = total.value;
    }
    query.value = "";
    resetFilters();
    model.value = filter.model ?? null;
    sampler.value = filter.sampler ?? null;
    rating.value = filter.rating ?? null;
    unrated.value = filter.unrated ?? false;
    if (filter.rating !== undefined) {
      ratingMode.value = "exact";
    }
    if (filter.formats?.length) {
      formats.value = [...filter.formats];
    }
    if (filter.parseStatuses?.length) {
      parseStatuses.value = [...filter.parseStatuses];
    }
    if (filter.term?.trim()) {
      const result = addQueryTerm("", filter.term, false);
      query.value = result.query;
    }
    statsLastFilter.value = { ...filter };
    statsAppliedKey.value = currentFilterKey();
    searchPending.value = false;
    recordSearchHistory();
    viewMode.value = "grid";
    void reset();
  }

  function setModel(value: string | null) {
    const next = value || null;
    if (model.value === next) return;
    model.value = next;
    activeSavedQueryId.value = null;
    viewMode.value = "grid";
    void reset();
  }

  function setSampler(value: string | null) {
    const next = value || null;
    if (sampler.value === next) return;
    sampler.value = next;
    activeSavedQueryId.value = null;
    viewMode.value = "grid";
    void reset();
  }

  function setHasWorkflow(value: boolean) {
    if (hasWorkflow.value === value) return;
    hasWorkflow.value = value;
    activeSavedQueryId.value = null;
    viewMode.value = "grid";
    void reset();
  }

  function applyAdvancedFilterChange() {
    activeSavedQueryId.value = null;
    viewMode.value = "grid";
    void reset();
  }

  function toggleTagFilter(id: number) {
    const next = tagIds.value.includes(id)
      ? tagIds.value.filter((item) => item !== id)
      : [...tagIds.value, id];
    setTagFilter(next, tagMode.value);
  }

  function setTagFilter(values: number[], mode: TagMode = tagMode.value) {
    tagIds.value = [...new Set(values)];
    tagMode.value = mode === "all" ? "all" : "any";
    activeSavedQueryId.value = null;
    viewMode.value = "grid";
    void reset();
  }

  function setTagMode(value: TagMode) {
    if (tagMode.value === value) return;
    tagMode.value = value === "all" ? "all" : "any";
    if (tagIds.value.length > 0) {
      activeSavedQueryId.value = null;
      viewMode.value = "grid";
      void reset();
    }
  }

  function showFavorite() {
    cancelQueryTimer();
    favoriteOnly.value = true;
    albumId.value = null;
    promptHash.value = null;
    activeSavedQueryId.value = null;
    viewMode.value = "grid";
    void reset();
  }

  function setAlbumFilter(id: number | null) {
    albumId.value = id;
    if (id !== null) {
      favoriteOnly.value = false;
      promptHash.value = null;
    }
    activeSavedQueryId.value = null;
    viewMode.value = "grid";
    void reset();
  }

  function setLoras(values: string[]) {
    loras.value = [...values];
    applyAdvancedFilterChange();
  }

  function setFormats(values: string[]) {
    formats.value = [...values];
    applyAdvancedFilterChange();
  }

  function setParseStatuses(values: string[]) {
    parseStatuses.value = [...values];
    applyAdvancedFilterChange();
  }

  function setDateFrom(value: string | null) {
    dateFrom.value = value || null;
    applyAdvancedFilterChange();
  }

  function setDateTo(value: string | null) {
    dateTo.value = value || null;
    applyAdvancedFilterChange();
  }

  function setWidthMin(value: number | null) {
    widthMin.value = value;
    applyAdvancedFilterChange();
  }

  function setWidthMax(value: number | null) {
    widthMax.value = value;
    applyAdvancedFilterChange();
  }

  function setHeightMin(value: number | null) {
    heightMin.value = value;
    applyAdvancedFilterChange();
  }

  function setHeightMax(value: number | null) {
    heightMax.value = value;
    applyAdvancedFilterChange();
  }

  function setStepsMin(value: number | null) {
    stepsMin.value = value;
    applyAdvancedFilterChange();
  }

  function setStepsMax(value: number | null) {
    stepsMax.value = value;
    applyAdvancedFilterChange();
  }

  function setCfgMin(value: number | null) {
    cfgMin.value = value;
    applyAdvancedFilterChange();
  }

  function setCfgMax(value: number | null) {
    cfgMax.value = value;
    applyAdvancedFilterChange();
  }

  function clearSearchWarnings() {
    searchWarnings.value = [];
  }

  function setActionNotice(message: string) {
    actionNotice.value = message;
  }

  function clearActionNotice() {
    actionNotice.value = null;
  }

  function setSort(value: SortKey) {
    if (sort.value === value) return;
    sort.value = value;
    activeSavedQueryId.value = null;
    void reset();
  }

  function setRatingMode(value: RatingMode) {
    if (ratingMode.value === value) return;
    ratingMode.value = value;
    if (rating.value !== null) {
      void reset();
    }
  }

  function showUnrated() {
    const wasGroups = viewMode.value === "groups";
    unrated.value = true;
    rating.value = null;
    activeSavedQueryId.value = null;
    viewMode.value = "grid";
    if (wasGroups) {
      promptHash.value = null;
    }
    void reset();
  }

  function showRating(stars: number) {
    const wasGroups = viewMode.value === "groups";
    rating.value = stars;
    unrated.value = false;
    activeSavedQueryId.value = null;
    viewMode.value = "grid";
    if (wasGroups) {
      promptHash.value = null;
    }
    void reset();
  }

  function resetAdvancedFilters() {
    loras.value = [];
    formats.value = [];
    parseStatuses.value = [];
    dateFrom.value = null;
    dateTo.value = null;
    widthMin.value = null;
    widthMax.value = null;
    heightMin.value = null;
    heightMax.value = null;
    stepsMin.value = null;
    stepsMax.value = null;
    cfgMin.value = null;
    cfgMax.value = null;
  }

  function resetFilters() {
    model.value = null;
    sampler.value = null;
    hasWorkflow.value = false;
    rating.value = null;
    unrated.value = false;
    promptHash.value = null;
    activeGroup.value = null;
    resetAdvancedFilters();
    tagIds.value = [];
    tagMode.value = "any";
    favoriteOnly.value = false;
    albumId.value = null;
    activeSavedQueryId.value = null;
  }

  function clearFilters() {
    clearStatsSession();
    model.value = null;
    sampler.value = null;
    hasWorkflow.value = false;
    rating.value = null;
    unrated.value = false;
    resetAdvancedFilters();
    tagIds.value = [];
    tagMode.value = "any";
    favoriteOnly.value = false;
    albumId.value = null;
    activeSavedQueryId.value = null;
    void reset();
  }

  function clearSearch(navigate = true) {
    cancelQueryTimer();
    clearStatsSession();
    query.value = "";
    searchPending.value = false;
    resetFilters();
    if (navigate || viewMode.value !== "promptAnalysis") {
      viewMode.value = "grid";
    }
    void reset();
  }

  function showAll() {
    clearSearch();
  }

  function showGroups() {
    cancelQueryTimer();
    clearStatsSession();
    promptAnalysisReturn.value = false;
    query.value = "";
    resetFilters();
    viewMode.value = "groups";
    activeIndex.value = null;
    directItem.value = null;
    selection.clear();
    useCompareStore().clear();
  }

  function showPromptAnalysis() {
    cancelQueryTimer();
    clearStatsSession();
    promptAnalysisReturn.value = false;
    searchPending.value = false;
    viewMode.value = "promptAnalysis";
    activeIndex.value = null;
    directItem.value = null;
    contextMenu.value = null;
    selection.clear();
    useCompareStore().clear();
  }

  function returnToPromptAnalysis() {
    cancelQueryTimer();
    searchPending.value = false;
    promptAnalysisReturn.value = false;
    viewMode.value = "promptAnalysis";
    activeIndex.value = null;
    directItem.value = null;
    contextMenu.value = null;
    selection.clear();
    useCompareStore().clear();
  }

  function setPromptAnalysisTab(value: "cloud" | "insights") {
    promptAnalysisTab.value = value === "insights" ? "insights" : "cloud";
  }

  function setPromptAnalysisSort(value: "count" | "average" | "bayesian") {
    promptAnalysisSort.value =
      value === "count" || value === "average" ? value : "bayesian";
  }

  function showDuplicates() {
    cancelQueryTimer();
    clearStatsSession();
    promptAnalysisReturn.value = false;
    searchPending.value = false;
    viewMode.value = "duplicates";
    activeIndex.value = null;
    directItem.value = null;
    contextMenu.value = null;
    selection.clear();
    useCompareStore().clear();
  }

  function showStats() {
    cancelQueryTimer();
    promptAnalysisReturn.value = false;
    if (viewMode.value === "grid") {
      if (isSearching.value || promptHash.value !== null) {
        statsGridParams.value = currentSearchSnapshot();
        statsGridCount.value = total.value;
      } else {
        statsGridParams.value = null;
        statsGridCount.value = null;
      }
    } else if (viewMode.value !== "stats") {
      statsGridParams.value = null;
      statsGridCount.value = null;
    }
    statsLastFilter.value = null;
    statsAppliedKey.value = null;
    statsScrollTop.value = 0;
    query.value = "";
    resetFilters();
    searchPending.value = false;
    searchWarnings.value = [];
    viewMode.value = "stats";
    activeIndex.value = null;
    directItem.value = null;
    contextMenu.value = null;
    selection.clear();
    useCompareStore().clear();
  }

  function returnToStats() {
    if (!isStatsDrilldown.value) {
      showStats();
      return;
    }
    if (
      statsGridParams.value === null &&
      (isSearching.value || promptHash.value !== null)
    ) {
      statsGridParams.value = currentSearchSnapshot();
      statsGridCount.value = total.value;
    }
    cancelQueryTimer();
    searchPending.value = false;
    promptAnalysisReturn.value = false;
    viewMode.value = "stats";
    activeIndex.value = null;
    directItem.value = null;
    contextMenu.value = null;
    selection.clear();
    useCompareStore().clear();
  }

  function showGridFromStats() {
    const params = statsGridParams.value;
    if (!params) return;
    hydrateSearchParams(params, null);
  }

  async function openGroup(group: PromptGroup) {
    cancelQueryTimer();
    query.value = "";
    resetFilters();
    promptHash.value = group.promptHash;
    activeGroup.value = group;
    viewMode.value = "grid";
    await reset();
  }

  async function setRating(id: number, stars: number | null) {
    const previous =
      findImage(id)?.stars ??
      (directItem.value?.id === id ? directItem.value.stars : null);
    if (previous === stars) return;
    updateImageStars(id, stars);
    adjustFilterOptionsForRating(previous, stars);
    try {
      if (stars === null) {
        await invokeClearRating(id);
      } else {
        await invokeSetRating(id, stars);
      }
    } catch (cause) {
      updateImageStars(id, previous);
      adjustFilterOptionsForRating(stars, previous);
      error.value = String(cause);
    }
  }

  function openContextMenu(
    image: ImageSummary,
    index: number,
    x: number,
    y: number,
  ) {
    contextMenu.value = { image, index, x, y };
  }

  function closeContextMenu() {
    contextMenu.value = null;
  }

  function detailToSummary(detail: ImageDetail): ImageSummary {
    return {
      id: detail.id,
      relPath: detail.relPath,
      fileSize: detail.fileSize,
      mtimeNs: detail.mtimeNs,
      width: detail.width,
      height: detail.height,
      parseStatus: detail.parseStatus,
      modelName: detail.modelName,
      stars: detail.stars,
      seed: detail.seed,
    };
  }

  async function resolveSelectedIds(): Promise<number[]> {
    if (!selection.selectAllActive) {
      return [...selection.selectedIds];
    }
    const all = await listImageIds(currentParams());
    return all.filter((id) => !selection.excludedIds.has(id));
  }

  function currentBatchTarget(): BatchTarget {
    if (selection.selectAllActive) {
      return {
        mode: "query",
        params: currentParams(0, PAGE_SIZE),
        excludeIds: [...selection.excludedIds],
      };
    }
    return { mode: "ids", ids: [...selection.selectedIds] };
  }

  async function resolveSelectedImages(): Promise<ImageSummary[]> {
    if (!selection.canCompare) return [];
    if (selection.selectAllActive) {
      await loadPage(0);
      return (pages.get(0) ?? [])
        .filter((item) => selection.isSelected(item.id))
        .slice(0, 4);
    }
    const ids = [...selection.selectedIds].slice(0, 4);
    const result: ImageSummary[] = [];
    for (const id of ids) {
      const item = findImage(id);
      if (item) {
        result.push(item);
        continue;
      }
      try {
        result.push(detailToSummary(await getImageDetail(id)));
      } catch {
        // Skip images that disappeared since selection.
      }
    }
    return result;
  }

  async function openCompareSelection(): Promise<boolean> {
    if (!selection.canCompare) return false;
    const items = await resolveSelectedImages();
    if (items.length < 2) {
      error.value = "无法加载选中的图片，请重新选择。";
      return false;
    }
    const compare = useCompareStore();
    compare.set(items);
    compare.open();
    return compare.isOpen;
  }

  function requestDelete(
    image: ImageSummary,
    options?: { fromCompare?: boolean },
  ) {
    contextMenu.value = null;
    deleteTarget.value = {
      kind: "image",
      image,
      fromCompare: options?.fromCompare,
    };
    deleteError.value = null;
    deleteNotice.value = null;
  }

  function requestDeleteSelection(options?: { keepLabel?: string }) {
    if (selection.count === 0) return;
    contextMenu.value = null;
    deleteTarget.value = { kind: "selection", keepLabel: options?.keepLabel };
    deleteError.value = null;
    deleteNotice.value = null;
  }

  function cancelDelete() {
    if (deleting.value) return;
    deleteTarget.value = null;
    deleteError.value = null;
  }

  function clearDeleteNotice() {
    deleteNotice.value = null;
  }

  async function confirmDelete(permanent: boolean): Promise<boolean> {
    const target = deleteTarget.value;
    if (!target || deleting.value) return false;
    deleting.value = true;
    deleteError.value = null;
    try {
      const batchTarget: BatchTarget =
        target.kind === "image"
          ? { mode: "ids", ids: [target.image.id] }
          : currentBatchTarget();
      const batch = useBatchStore();
      const result = await batch.remove(batchTarget, permanent);
      if (!result) {
        deleteError.value = batch.error ?? "删除失败。";
        return false;
      }
      const failedIds = new Set(result.failed.map((failure) => failure.id));
      if (result.failed.length > 0) {
        const preview = result.failed
          .slice(0, 3)
          .map((failure) => `${failure.relPath}：${failure.error}`)
          .join("；");
        deleteError.value =
          result.failed.length > 3
            ? `${result.failed.length} 张图片删除失败：${preview}…`
            : preview;
      }
      if (result.applied === 0) {
        return false;
      }

      const compare = useCompareStore();
      let detailAfterDelete: ImageSummary | null = null;
      if (target.kind === "image") {
        const wasActive = activeItem.value?.id === target.image.id;
        const inCompare = compare.selected.some(
          (item) => item.id === target.image.id,
        );
        const remaining = inCompare
          ? compare.selected.filter((item) => item.id !== target.image.id)
          : [];
        if (!failedIds.has(target.image.id)) {
          selection.remove(target.image.id);
        }
        if (inCompare && !failedIds.has(target.image.id)) {
          compare.set(remaining);
        }
        if (wasActive) {
          close();
        }
        if (target.fromCompare && remaining.length === 1) {
          detailAfterDelete = remaining[0];
        }
      } else {
        selection.clear();
      }

      if (result.failed.length === 0) {
        deleteTarget.value = null;
      }
      deleteNotice.value = permanent
        ? `已永久删除 ${result.applied.toLocaleString()} 张图片。`
        : `已将 ${result.applied.toLocaleString()} 张图片移到回收站。`;
      await refresh();
      void useGroupsStore().refresh();
      if (detailAfterDelete) {
        openImage(detailAfterDelete);
      }
      return result.failed.length === 0;
    } catch (cause) {
      deleteError.value = String(cause);
      return false;
    } finally {
      deleting.value = false;
    }
  }

  function clearError() {
    error.value = null;
  }

  function findImageIndex(id: number): number | null {
    const location = imageLocations.get(id);
    if (!location) return null;
    return location.pageIndex * PAGE_SIZE + location.index;
  }

  function openImage(image: ImageSummary) {
    const index = findImageIndex(image.id);
    if (index !== null) {
      activeIndex.value = index;
      directItem.value = null;
      return;
    }
    activeIndex.value = null;
    directItem.value = image;
  }

  async function openAt(index: number) {
    await ensurePageFor(index);
    if (itemAt(index)) {
      directItem.value = null;
      activeIndex.value = index;
    }
  }

  async function step(delta: number) {
    if (activeIndex.value === null) return;
    const target = activeIndex.value + delta;
    if (target < 0 || target >= total.value) return;
    await ensurePageFor(target);
    if (itemAt(target)) {
      activeIndex.value = target;
    }
  }

  function close() {
    activeIndex.value = null;
    directItem.value = null;
    if (searchPending.value) {
      searchPending.value = false;
      applyQuery();
    }
  }

  async function init() {
    if (initialized.value) return;
    initialized.value = true;
    await listen<IndexProgress>("index:changed", () => {
      revision.value += 1;
      void refresh();
    });
  }

  return {
    pages,
    total,
    loaded,
    generation,
    revision,
    error,
    activeIndex,
    activeItem,
    detailOpen,
    contextMenu,
    deleteTarget,
    deleteCount,
    deleteLabel,
    deleteKeepLabel,
    deleting,
    deleteError,
    deleteNotice,
    selection,
    query,
    searchPending,
    model,
    sampler,
    hasWorkflow,
    rating,
    ratingMode,
    unrated,
    sort,
    promptHash,
    loras,
    formats,
    parseStatuses,
    dateFrom,
    dateTo,
    widthMin,
    widthMax,
    heightMin,
    heightMax,
    stepsMin,
    stepsMax,
    cfgMin,
    cfgMax,
    tagIds,
    tagMode,
    favoriteOnly,
    albumId,
    activeSavedQueryId,
    searchHistory,
    searchWarnings,
    actionNotice,
    viewMode,
    filterOptions,
    activeGroup,
    hasFilters,
    isSearching,
    isStatsDrilldown,
    statsGridParams,
    statsGridCount,
    statsLastFilter,
    statsScrollTop,
    canReturnToPromptAnalysis,
    promptAnalysisTab,
    promptAnalysisSort,
    itemAt,
    ensureRange,
    ensurePageFor,
    reset,
    resetWorkspace,
    refresh,
    loadFilterOptions,
    setQuery,
    addSearchTerm,
    applyQuery,
    applyPromptAnalysisQuery,
    applyStatsFilter,
    setModel,
    setSampler,
    setHasWorkflow,
    setLoras,
    setFormats,
    setParseStatuses,
    setDateFrom,
    setDateTo,
    setWidthMin,
    setWidthMax,
    setHeightMin,
    setHeightMax,
    setStepsMin,
    setStepsMax,
    setCfgMin,
    setCfgMax,
    toggleTagFilter,
    setTagFilter,
    setTagMode,
    showFavorite,
    setAlbumFilter,
    currentSearchSnapshot,
    applySavedQuery,
    applySearchHistoryEntry,
    clearSearchHistory,
    clearSearchWarnings,
    setActionNotice,
    clearActionNotice,
    setSort,
    setRatingMode,
    showUnrated,
    showRating,
    clearFilters,
    clearSearch,
    showAll,
    showGroups,
    showPromptAnalysis,
    returnToPromptAnalysis,
    setPromptAnalysisTab,
    setPromptAnalysisSort,
    showDuplicates,
    showStats,
    returnToStats,
    showGridFromStats,
    setStatsScrollTop,
    openGroup,
    setRating,
    clearError,
    openContextMenu,
    closeContextMenu,
    requestDelete,
    requestDeleteSelection,
    resolveSelectedIds,
    currentBatchTarget,
    cancelDelete,
    clearDeleteNotice,
    confirmDelete,
    openCompareSelection,
    openImage,
    openAt,
    step,
    close,
    init,
  };
});
