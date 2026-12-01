<script setup lang="ts">
import { exportContactSheet, pickSaveFile } from "@/api/backend";
import { useExportStore } from "@/stores/export";
import { useLibraryStore } from "@/stores/library";
import { useOrganizeStore } from "@/stores/organize";
import { useSelectionStore } from "@/stores/selection";

const library = useLibraryStore();
const organize = useOrganizeStore();
const selection = useSelectionStore();
const exportStore = useExportStore();

async function tagSelection() {
  const ids = await library.resolveSelectedIds();
  if (ids.length > 0) organize.openTagPicker(ids);
}

async function addSelectionToAlbum() {
  const ids = await library.resolveSelectedIds();
  if (ids.length > 0) organize.openAlbumPicker(ids);
}

async function favoriteSelection() {
  const ids = await library.resolveSelectedIds();
  if (ids.length > 0) await organize.setFavorite(ids, true);
}

async function exportSelection() {
  const ids = await library.resolveSelectedIds();
  if (ids.length > 0) exportStore.openWithIds(ids);
}

async function makeContactSheet() {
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
</script>

<template>
  <div v-if="selection.count > 0" class="selection-bar">
    <span class="selection-count">
      已选 {{ selection.count.toLocaleString() }} 张
    </span>
    <span v-if="selection.count > 4" class="selection-hint">
      对比最多 4 张
    </span>
    <span v-else-if="selection.count < 2" class="selection-hint">
      至少选择 2 张可对比
    </span>
    <span class="selection-spacer" />
    <button
      class="button primary"
      type="button"
      :disabled="!selection.canCompare"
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
    <button class="button ghost" type="button" @click="addSelectionToAlbum">
      加入相册…
    </button>
    <button class="button ghost" type="button" @click="exportSelection">
      导出选中…
    </button>
    <button
      class="button ghost"
      type="button"
      :disabled="selection.count < 2 || selection.count > 24"
      @click="makeContactSheet"
    >
      联系表…
    </button>
    <button
      class="button danger"
      type="button"
      @click="library.requestDeleteSelection()"
    >
      删除选中…
    </button>
    <button class="button ghost" type="button" @click="selection.clear()">
      取消
    </button>
  </div>
</template>
