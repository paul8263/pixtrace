import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { defineStore } from "pinia";
import { computed, ref } from "vue";
import {
  batchAddToAlbum,
  batchDelete,
  batchMove,
  batchRemoveFromAlbum,
  batchRename,
  batchSetFavorite,
  batchSetRating,
  batchSetTags,
  cancelBatch,
  previewBatchRename,
  undoLastBatch,
  type BatchProgress,
  type BatchResult,
  type BatchTarget,
  type RenamePreview,
} from "@/api/backend";

export interface BatchDialogTarget {
  target: BatchTarget;
  count: number;
}

interface BatchToast {
  message: string;
  undoable: boolean;
}

export const useBatchStore = defineStore("batch", () => {
  const progress = ref<BatchProgress | null>(null);
  const toast = ref<BatchToast | null>(null);
  const error = ref<string | null>(null);
  const moveDialog = ref<BatchDialogTarget | null>(null);
  const renameDialog = ref<BatchDialogTarget | null>(null);
  const initialized = ref(false);

  const running = computed(() => progress.value?.running === true);
  const undoable = computed(() => toast.value?.undoable === true);

  let toastTimer: ReturnType<typeof setTimeout> | null = null;
  let unlisten: UnlistenFn | null = null;

  async function init() {
    if (initialized.value) return;
    initialized.value = true;
    unlisten = await listen<BatchProgress>("batch:progress", (event) => {
      progress.value = event.payload;
    });
  }

  function showToast(message: string, canUndo: boolean) {
    toast.value = { message, undoable: canUndo };
    window.clearTimeout(toastTimer ?? undefined);
    toastTimer = window.setTimeout(
      () => {
        toast.value = null;
      },
      canUndo ? 12_000 : 5_000,
    );
  }

  function clearToast() {
    toast.value = null;
    window.clearTimeout(toastTimer ?? undefined);
  }

  function finish(result: BatchResult) {
    const failed = result.failed.length;
    const message = result.canceled
      ? `${result.label}已取消，完成 ${result.applied.toLocaleString()} 张`
      : failed > 0
        ? `${result.label}完成 ${result.applied.toLocaleString()} 张，${failed.toLocaleString()} 张失败`
        : `${result.label}完成 ${result.applied.toLocaleString()} 张`;
    showToast(message, result.undoAvailable);
    return result;
  }

  async function run(task: () => Promise<BatchResult>): Promise<BatchResult | null> {
    error.value = null;
    try {
      const result = await task();
      finish(result);
      return result;
    } catch (cause) {
      error.value = String(cause);
      showToast(String(cause), false);
      return null;
    }
  }

  async function setRating(target: BatchTarget, stars: number | null) {
    return run(() => batchSetRating(target, stars));
  }

  async function setTags(
    target: BatchTarget,
    addTagIds: number[],
    removeTagIds: number[],
  ) {
    return run(() => batchSetTags(target, addTagIds, removeTagIds));
  }

  async function setFavorite(target: BatchTarget, favorite: boolean) {
    return run(() => batchSetFavorite(target, favorite));
  }

  async function addToAlbum(target: BatchTarget, albumId: number) {
    return run(() => batchAddToAlbum(target, albumId));
  }

  async function removeFromAlbum(target: BatchTarget, albumId: number) {
    return run(() => batchRemoveFromAlbum(target, albumId));
  }

  async function remove(target: BatchTarget, permanent: boolean) {
    return run(() => batchDelete(target, permanent));
  }

  async function move(
    target: BatchTarget,
    destination: string,
    preserveRelative: boolean,
  ) {
    return run(() => batchMove(target, destination, preserveRelative));
  }

  async function rename(target: BatchTarget, template: string) {
    return run(() => batchRename(target, template));
  }

  async function previewRename(
    target: BatchTarget,
    template: string,
  ): Promise<RenamePreview | null> {
    error.value = null;
    try {
      return await previewBatchRename(target, template);
    } catch (cause) {
      error.value = String(cause);
      return null;
    }
  }

  async function undo() {
    error.value = null;
    try {
      const result = await undoLastBatch();
      showToast(result.label, false);
      return result;
    } catch (cause) {
      error.value = String(cause);
      showToast(String(cause), false);
      return null;
    }
  }

  async function cancel() {
    try {
      await cancelBatch();
    } catch (cause) {
      error.value = String(cause);
    }
  }

  function openMove(target: BatchTarget, count: number) {
    moveDialog.value = { target, count };
  }

  function closeMove() {
    moveDialog.value = null;
  }

  function openRename(target: BatchTarget, count: number) {
    renameDialog.value = { target, count };
  }

  function closeRename() {
    renameDialog.value = null;
  }

  function dispose() {
    unlisten?.();
    unlisten = null;
    window.clearTimeout(toastTimer ?? undefined);
  }

  return {
    progress,
    toast,
    error,
    moveDialog,
    renameDialog,
    running,
    undoable,
    init,
    dispose,
    showToast,
    clearToast,
    setRating,
    setTags,
    setFavorite,
    addToAlbum,
    removeFromAlbum,
    remove,
    move,
    rename,
    previewRename,
    undo,
    cancel,
    openMove,
    closeMove,
    openRename,
    closeRename,
  };
});
