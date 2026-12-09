<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref } from "vue";
import { exportContactSheet, pickSaveFile } from "@/api/backend";
import { useBatchStore } from "@/stores/batch";
import { useExportStore } from "@/stores/export";
import { useGroupsStore } from "@/stores/groups";
import { useLibraryStore } from "@/stores/library";
import { useOrganizeStore } from "@/stores/organize";
import { useSelectionStore } from "@/stores/selection";

const library = useLibraryStore();
const organize = useOrganizeStore();
const batch = useBatchStore();
const groups = useGroupsStore();
const selection = useSelectionStore();
const exportStore = useExportStore();

const moreOpen = ref(false);
const moreButton = ref<HTMLButtonElement | null>(null);
const moreMenu = ref<HTMLDivElement | null>(null);
const moreRoot = ref<HTMLDivElement | null>(null);

const compareHint = computed(() => {
  if (selection.count < 2) return "至少选择 2 张可对比";
  if (selection.count > 4) return "对比最多 4 张";
  return "对比选中图片";
});

const contactSheetDisabled = computed(
  () => selection.count < 2 || selection.count > 24,
);
const contactSheetHint = computed(() => {
  if (selection.count < 2) return "至少选择 2 张";
  if (selection.count > 24) return "最多 24 张";
  return "生成 PNG 联系表";
});

async function refreshAfterBatch() {
  await Promise.all([
    library.refresh(),
    organize.refresh(),
    groups.refresh(),
  ]);
}

function tagSelection() {
  organize.openTagPickerTarget(library.currentBatchTarget(), selection.count);
}

function addSelectionToAlbum() {
  organize.openAlbumPickerTarget(library.currentBatchTarget(), selection.count);
}

async function favoriteSelection() {
  const result = await batch.setFavorite(library.currentBatchTarget(), true);
  if (result) {
    organize.markChanged();
    await refreshAfterBatch();
  }
}

function exportSelection() {
  exportStore.openWithTarget(library.currentBatchTarget(), selection.count);
}

async function setBatchRating(stars: number | null) {
  closeMenu();
  const result = await batch.setRating(library.currentBatchTarget(), stars);
  if (result) await refreshAfterBatch();
}

function openMoveDialog() {
  closeMenu();
  batch.openMove(library.currentBatchTarget(), selection.count);
}

function openRenameDialog() {
  closeMenu();
  batch.openRename(library.currentBatchTarget(), selection.count);
}

async function makeContactSheet() {
  if (selection.count < 2 || selection.count > 24) {
    library.setActionNotice("联系表需要选择 2–24 张图片。");
    return;
  }
  const ids = await library.resolveSelectedIds();
  if (ids.length < 2 || ids.length > 24) {
    library.setActionNotice("联系表需要选择 2–24 张图片。");
    return;
  }
  const path = await pickSaveFile(
    `pixtrace-contact-sheet-${new Date().toISOString().slice(0, 10)}.png`,
    [{ name: "PNG", extensions: ["png"] }],
  );
  if (!path) return;
  try {
    const file = await exportContactSheet(ids, path, 4, 256);
    library.setActionNotice(`联系表已生成：${file}`);
  } catch (cause) {
    library.setActionNotice(`生成联系表失败：${String(cause)}`);
  }
}

function enabledMenuItems(): HTMLButtonElement[] {
  if (!moreMenu.value) return [];
  return [
    ...moreMenu.value.querySelectorAll<HTMLButtonElement>(
      ".selection-more-item:not(:disabled)",
    ),
  ];
}

function focusMenuItem(index: number) {
  const items = enabledMenuItems();
  if (items.length === 0) return;
  const normalized = (index + items.length) % items.length;
  items[normalized]?.focus();
}

async function openMenu() {
  if (moreOpen.value) return;
  moreOpen.value = true;
  await nextTick();
  focusMenuItem(0);
}

function closeMenu(refocus = false) {
  if (!moreOpen.value) return;
  moreOpen.value = false;
  if (refocus) {
    void nextTick(() => moreButton.value?.focus());
  }
}

function toggleMenu() {
  if (moreOpen.value) closeMenu(true);
  else void openMenu();
}

function onMoreKeydown(event: KeyboardEvent) {
  if (event.key === "Escape") {
    event.preventDefault();
    event.stopPropagation();
    closeMenu(true);
    return;
  }
  if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
  event.preventDefault();
  const items = enabledMenuItems();
  if (items.length === 0) return;
  const current = items.indexOf(document.activeElement as HTMLButtonElement);
  const next =
    event.key === "ArrowDown"
      ? current < 0
        ? 0
        : (current + 1) % items.length
      : current <= 0
        ? items.length - 1
        : current - 1;
  items[next]?.focus();
}

function run(action: () => void | Promise<void>) {
  closeMenu();
  void action();
}

function requestDelete() {
  closeMenu();
  library.requestDeleteSelection();
}

function onDocumentPointerDown(event: PointerEvent) {
  if (!moreOpen.value) return;
  const target = event.target as Node | null;
  if (target && moreRoot.value?.contains(target)) return;
  closeMenu();
}

function onDocumentKeydown(event: KeyboardEvent) {
  if (event.key === "Escape" && moreOpen.value) {
    event.preventDefault();
    closeMenu(true);
  }
}

onMounted(() => {
  document.addEventListener("pointerdown", onDocumentPointerDown);
  document.addEventListener("keydown", onDocumentKeydown);
});

onBeforeUnmount(() => {
  document.removeEventListener("pointerdown", onDocumentPointerDown);
  document.removeEventListener("keydown", onDocumentKeydown);
});
</script>

<template>
  <div v-if="selection.count > 0" class="selection-bar">
    <div class="selection-summary">
      <span class="selection-count">
        已选 {{ selection.count.toLocaleString() }} 张
      </span>
      <span v-if="selection.count > 4" class="selection-hint">
        对比最多 4 张
      </span>
      <span v-else-if="selection.count < 2" class="selection-hint">
        至少选择 2 张可对比
      </span>
    </div>
    <span class="selection-spacer" />
    <button
      class="button primary"
      type="button"
      :disabled="!selection.canCompare"
      :title="compareHint"
      :aria-label="compareHint"
      @click="library.openCompareSelection()"
    >
      对比
    </button>
    <button class="button ghost" type="button" @click="favoriteSelection">
      收藏
    </button>
    <button class="button ghost" type="button" @click="tagSelection">
      标签…
    </button>
    <div ref="moreRoot" class="selection-more" @keydown="onMoreKeydown">
      <button
        ref="moreButton"
        class="button ghost selection-more-button"
        type="button"
        aria-haspopup="menu"
        :aria-expanded="moreOpen"
        @click="toggleMenu"
        @keydown.down.prevent="openMenu"
      >
        更多…
      </button>
      <div
        v-if="moreOpen"
        ref="moreMenu"
        class="selection-more-menu"
        role="menu"
        aria-label="更多图片操作"
      >
        <div class="selection-more-rating" role="group" aria-label="批量评级">
          <span>评级</span>
          <button
            v-for="stars in 5"
            :key="stars"
            class="selection-rating-star"
            type="button"
            :title="`设置为 ${stars} 星`"
            @click="setBatchRating(stars)"
          >
            ★
          </button>
          <button
            class="selection-rating-clear"
            type="button"
            @click="setBatchRating(null)"
          >
            清除
          </button>
        </div>
        <div class="selection-more-separator" role="separator" />
        <button
          class="selection-more-item"
          type="button"
          role="menuitem"
          @click="run(addSelectionToAlbum)"
        >
          加入相册…
        </button>
        <button
          class="selection-more-item"
          type="button"
          role="menuitem"
          @click="openMoveDialog"
        >
          移动到…
        </button>
        <button
          class="selection-more-item"
          type="button"
          role="menuitem"
          @click="openRenameDialog"
        >
          重命名…
        </button>
        <button
          class="selection-more-item"
          type="button"
          role="menuitem"
          @click="run(exportSelection)"
        >
          导出选中…
        </button>
        <button
          class="selection-more-item"
          type="button"
          role="menuitem"
          :disabled="contactSheetDisabled"
          :title="contactSheetHint"
          @click="run(makeContactSheet)"
        >
          <span>联系表…</span>
          <small>{{ contactSheetHint }}</small>
        </button>
        <div class="selection-more-separator" role="separator" />
        <button
          class="selection-more-item danger"
          type="button"
          role="menuitem"
          @click="requestDelete"
        >
          删除选中…
        </button>
      </div>
    </div>
    <button class="button ghost" type="button" @click="selection.clear()">
      取消
    </button>
  </div>
</template>
