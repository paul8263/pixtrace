import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { defineStore } from "pinia";
import { computed, ref } from "vue";
import {
  cancelFingerprintScan,
  findSimilarImages,
  getFingerprintProgress,
  getFingerprintSummary,
  listExactDuplicateGroups,
  listPromptVariantGroups,
  listSimilarDuplicateGroups,
  startFingerprintScan,
  type DuplicateGroup,
  type DuplicateItem,
  type FingerprintProgress,
  type FingerprintSummary,
} from "@/api/backend";

export type DuplicateTab = "exact" | "similar" | "variant";

const THRESHOLD_KEY = "pixtrace.similarThreshold";
const PAGE_SIZE = 20;

function loadThreshold(): number {
  try {
    const raw = localStorage.getItem(THRESHOLD_KEY);
    if (raw === null) return 6;
    const value = Number(raw);
    if (Number.isFinite(value)) {
      return Math.min(64, Math.max(0, Math.round(value)));
    }
  } catch {
    // Use the default threshold.
  }
  return 6;
}

export const useDuplicatesStore = defineStore("duplicates", () => {
  const tab = ref<DuplicateTab>("similar");
  const threshold = ref(loadThreshold());
  const groups = ref<DuplicateGroup[]>([]);
  const total = ref(0);
  const loading = ref(false);
  const error = ref<string | null>(null);
  const progress = ref<FingerprintProgress | null>(null);
  const summary = ref<FingerprintSummary | null>(null);
  const similarSource = ref<{ id: number; relPath: string } | null>(null);
  const similarItems = ref<DuplicateItem[]>([]);
  const similarLoading = ref(false);
  const keepOverrides = ref<Record<string, number>>({});
  const initialized = ref(false);

  const running = computed(() => progress.value?.running === true);
  const hasMore = computed(() => groups.value.length < total.value);

  let unlistenProgress: UnlistenFn | null = null;
  let wasRunning = false;
  let loadToken = 0;

  async function init() {
    if (initialized.value) return;
    initialized.value = true;
    progress.value = await getFingerprintProgress().catch(() => null);
    wasRunning = progress.value?.running === true;
    unlistenProgress = await listen<FingerprintProgress>(
      "fingerprint:progress",
      (event) => {
        progress.value = event.payload;
        if (wasRunning && !event.payload.running) {
          void refresh();
        }
        wasRunning = event.payload.running;
      },
    );
    await refresh();
  }

  async function refresh() {
    await Promise.all([loadSummary(), loadGroups(true)]);
  }

  async function loadSummary() {
    try {
      summary.value = await getFingerprintSummary();
    } catch (cause) {
      error.value = String(cause);
    }
  }

  async function loadGroups(reset: boolean) {
    const token = ++loadToken;
    if (!reset && (loading.value || !hasMore.value)) return;
    loading.value = true;
    error.value = null;
    const offset = reset ? 0 : groups.value.length;
    try {
      const page =
        tab.value === "exact"
          ? await listExactDuplicateGroups(offset, PAGE_SIZE)
          : tab.value === "variant"
            ? await listPromptVariantGroups(offset, PAGE_SIZE)
            : await listSimilarDuplicateGroups(
                threshold.value,
                offset,
                PAGE_SIZE,
              );
      if (token !== loadToken) return;
      groups.value = reset ? page.items : [...groups.value, ...page.items];
      total.value = page.total;
    } catch (cause) {
      if (token === loadToken) error.value = String(cause);
    } finally {
      if (token === loadToken) loading.value = false;
    }
  }

  async function setTab(next: DuplicateTab) {
    if (tab.value === next) return;
    tab.value = next;
    similarSource.value = null;
    similarItems.value = [];
    groups.value = [];
    total.value = 0;
    await loadGroups(true);
  }

  async function setThreshold(value: number) {
    threshold.value = Math.min(64, Math.max(0, Math.round(value)));
    try {
      localStorage.setItem(THRESHOLD_KEY, String(threshold.value));
    } catch {
      // Threshold persistence is optional.
    }
    if (tab.value === "similar") {
      groups.value = [];
      total.value = 0;
      await loadGroups(true);
    }
  }

  async function scan(force = false) {
    error.value = null;
    try {
      const started = await startFingerprintScan(force);
      if (!started) return;
      const current = await getFingerprintProgress().catch(() => null);
      if (current?.running) progress.value = current;
    } catch (cause) {
      error.value = String(cause);
    }
  }

  async function cancel() {
    try {
      await cancelFingerprintScan();
    } catch (cause) {
      error.value = String(cause);
    }
  }

  async function findSimilar(imageId: number, relPath: string) {
    similarSource.value = { id: imageId, relPath };
    similarItems.value = [];
    similarLoading.value = true;
    error.value = null;
    try {
      similarItems.value = await findSimilarImages(
        imageId,
        threshold.value,
        100,
      );
    } catch (cause) {
      error.value = String(cause);
    } finally {
      similarLoading.value = false;
    }
  }

  function clearSimilar() {
    similarSource.value = null;
    similarItems.value = [];
  }

  function groupKey(group: DuplicateGroup): string {
    return `${group.kind}:${group.key || group.items.map((item) => item.id).sort((a, b) => a - b).join(",")}`;
  }

  function keepIdFor(group: DuplicateGroup): number {
    const override = keepOverrides.value[groupKey(group)];
    if (override && group.items.some((item) => item.id === override)) {
      return override;
    }
    return group.keepId;
  }

  function setKeep(group: DuplicateGroup, id: number) {
    keepOverrides.value = {
      ...keepOverrides.value,
      [groupKey(group)]: id,
    };
  }

  function isKeepOverridden(group: DuplicateGroup): boolean {
    const override = keepOverrides.value[groupKey(group)];
    return override !== undefined && group.items.some((item) => item.id === override);
  }

  function dispose() {
    unlistenProgress?.();
    unlistenProgress = null;
  }

  return {
    tab,
    threshold,
    groups,
    total,
    loading,
    error,
    progress,
    summary,
    similarSource,
    similarItems,
    similarLoading,
    keepOverrides,
    running,
    hasMore,
    init,
    refresh,
    loadSummary,
    loadGroups,
    setTab,
    setThreshold,
    scan,
    cancel,
    findSimilar,
    clearSimilar,
    groupKey,
    keepIdFor,
    setKeep,
    isKeepOverridden,
    dispose,
  };
});
