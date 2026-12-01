import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { defineStore } from "pinia";
import { computed, ref } from "vue";
import {
  cancelExport,
  exportImages,
  exportImagesTarget,
  pickExportDirectory,
  type BatchTarget,
  type ExportProgress,
  type ExportResult,
} from "@/api/backend";

const LAST_DIR_KEY = "pixtrace.exportDir";

function loadDirectory(): string {
  try {
    return localStorage.getItem(LAST_DIR_KEY) ?? "";
  } catch {
    return "";
  }
}

function saveDirectory(path: string) {
  try {
    localStorage.setItem(LAST_DIR_KEY, path);
  } catch {
    // Persisting the last export directory is optional.
  }
}

export const useExportStore = defineStore("export", () => {
  const isOpen = ref(false);
  const ids = ref<number[]>([]);
  const target = ref<BatchTarget | null>(null);
  const targetCount = ref(0);
  const outputDir = ref(loadDirectory());
  const scaleMode = ref<"original" | "percent">("original");
  const scalePercent = ref(75);
  const includeMetadata = ref(false);
  const metadataFormat = ref<"json" | "csv">("json");
  const busy = ref(false);
  const canceling = ref(false);
  const error = ref<string | null>(null);
  const progress = ref<ExportProgress | null>(null);
  const result = ref<ExportResult | null>(null);

  const count = computed(() =>
    target.value ? targetCount.value : ids.value.length,
  );

  function openWithIds(nextIds: number[]) {
    if (busy.value || nextIds.length === 0) return;
    target.value = null;
    targetCount.value = 0;
    ids.value = [...nextIds];
    isOpen.value = true;
    error.value = null;
    progress.value = null;
    result.value = null;
    canceling.value = false;
  }

  function openWithTarget(nextTarget: BatchTarget, nextCount: number) {
    if (busy.value || nextCount <= 0) return;
    ids.value = [];
    target.value = nextTarget;
    targetCount.value = nextCount;
    isOpen.value = true;
    error.value = null;
    progress.value = null;
    result.value = null;
    canceling.value = false;
  }

  function close() {
    if (busy.value) return;
    isOpen.value = false;
  }

  async function chooseDirectory() {
    const selected = await pickExportDirectory();
    if (!selected) return;
    outputDir.value = selected;
    saveDirectory(selected);
  }

  function effectivePercent(): number {
    if (scaleMode.value === "original") return 100;
    return Math.min(100, Math.max(10, Math.round(scalePercent.value || 100)));
  }

  async function start() {
    if (busy.value) return;
    if (count.value === 0) {
      error.value = "没有需要导出的图片。";
      return;
    }
    if (!outputDir.value.trim()) {
      error.value = "请选择导出目录。";
      return;
    }

    busy.value = true;
    canceling.value = false;
    error.value = null;
    result.value = null;
    progress.value = {
      running: true,
      total: count.value,
      done: 0,
      failed: 0,
      phase: "准备导出",
      current: null,
    };

    let unlisten: UnlistenFn | null = null;
    try {
      unlisten = await listen<ExportProgress>("export:progress", (event) => {
        progress.value = event.payload;
      });
      result.value = target.value
        ? await exportImagesTarget(
            target.value,
            outputDir.value,
            effectivePercent(),
            includeMetadata.value,
            metadataFormat.value,
          )
        : await exportImages(
            ids.value,
            outputDir.value,
            effectivePercent(),
            includeMetadata.value,
            metadataFormat.value,
          );
      saveDirectory(outputDir.value);
    } catch (cause) {
      error.value = String(cause);
    } finally {
      busy.value = false;
      canceling.value = false;
      unlisten?.();
    }
  }

  async function cancel() {
    if (!busy.value || canceling.value) return;
    canceling.value = true;
    try {
      await cancelExport();
    } catch {
      canceling.value = false;
    }
  }

  return {
    isOpen,
    ids,
    target,
    count,
    outputDir,
    scaleMode,
    scalePercent,
    includeMetadata,
    metadataFormat,
    busy,
    canceling,
    error,
    progress,
    result,
    openWithIds,
    openWithTarget,
    close,
    chooseDirectory,
    start,
    cancel,
  };
});
