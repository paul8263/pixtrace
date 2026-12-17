<script setup lang="ts">
import { computed, defineAsyncComponent, ref } from "vue";
import { exportMetadataTarget, pickSaveFile } from "@/api/backend";
import PromptGroupContext from "@/components/groups/PromptGroupContext.vue";
import DeleteImageDialog from "@/components/library/DeleteImageDialog.vue";
import ExportDialog from "@/components/library/ExportDialog.vue";
import ImageContextMenu from "@/components/library/ImageContextMenu.vue";
import SelectionActionBar from "@/components/library/SelectionActionBar.vue";
import VirtualImageGrid from "@/components/library/VirtualImageGrid.vue";
import EmptyState from "@/components/common/EmptyState.vue";
import ModalTransition from "@/components/common/ModalTransition.vue";

const CompareOverlay = defineAsyncComponent(
  () => import("@/components/compare/CompareOverlay.vue"),
);
const DetailOverlay = defineAsyncComponent(
  () => import("@/components/detail/DetailOverlay.vue"),
);
const PromptGroupView = defineAsyncComponent(
  () => import("@/components/groups/PromptGroupView.vue"),
);
const PromptAnalysisView = defineAsyncComponent(
  () => import("@/components/wordcloud/PromptAnalysisView.vue"),
);
const DuplicateView = defineAsyncComponent(
  () => import("@/components/duplicates/DuplicateView.vue"),
);
const StatsView = defineAsyncComponent(
  () => import("@/components/stats/StatsView.vue"),
);
import { useBatchStore } from "@/stores/batch";
import { useCompareStore } from "@/stores/compare";
import { useDuplicatesStore } from "@/stores/duplicates";
import { useExportStore } from "@/stores/export";
import { useLibraryStore } from "@/stores/library";
import { useOrganizeStore } from "@/stores/organize";
import { useSelectionStore } from "@/stores/selection";
import { useWorkspaceStore } from "@/stores/workspace";

const store = useWorkspaceStore();
const library = useLibraryStore();
const organize = useOrganizeStore();
const selection = useSelectionStore();
const compare = useCompareStore();
const batch = useBatchStore();
const duplicates = useDuplicatesStore();
const exportStore = useExportStore();
const listExporting = ref(false);
const listExportNotice = ref<string | null>(null);

const total = computed(() => {
  if (library.isSearching || library.promptHash) return library.total;
  return library.total || store.workspace?.imageCount || 0;
});

const title = computed(() => {
  if (library.activeSavedQueryId !== null) {
    const saved = organize.savedQueries.find(
      (query) => query.id === library.activeSavedQueryId,
    );
    if (saved) return saved.name;
  }
  if (library.albumId !== null) {
    const album = organize.albums.find((item) => item.id === library.albumId);
    if (album) return `相册：${album.name}`;
  }
  if (library.favoriteOnly) return "收藏";
  if (library.promptHash) return "同提示词图像";
  if (library.isSearching) return "搜索结果";
  return "全部图片";
});

function openContextImage() {
  const menu = library.contextMenu;
  if (!menu) return;
  library.closeContextMenu();
  void library.openAt(menu.index);
}

function requestDeleteFromMenu() {
  const menu = library.contextMenu;
  if (!menu) return;
  library.closeContextMenu();
  if (selection.count > 0 && selection.isSelected(menu.image.id)) {
    library.requestDeleteSelection();
  } else {
    library.requestDelete(menu.image);
  }
}

function contextBatchTarget() {
  const menu = library.contextMenu;
  if (!menu) return null;
  library.closeContextMenu();
  return {
    image: menu.image,
    target: library.currentBatchTarget(),
    count: Math.max(1, selection.count),
  };
}

function exportFromMenu() {
  const context = contextBatchTarget();
  if (context) exportStore.openWithTarget(context.target, context.count);
}

async function favoriteFromMenu() {
  const context = contextBatchTarget();
  if (!context) return;
  if (context.count === 1) {
    await organize.toggleFavorite([context.image.id]);
    return;
  }
  const result = await batch.setFavorite(context.target, true);
  if (result) {
    organize.markChanged();
    await Promise.all([
      library.refresh(),
      organize.refresh(),
    ]);
  }
}

function tagFromMenu() {
  const context = contextBatchTarget();
  if (context) organize.openTagPickerTarget(context.target, context.count);
}

function albumFromMenu() {
  const context = contextBatchTarget();
  if (context) organize.openAlbumPickerTarget(context.target, context.count);
}

function similarFromMenu() {
  const menu = library.contextMenu;
  if (!menu) return;
  library.closeContextMenu();
  library.showDuplicates();
  void duplicates.findSimilar(menu.image.id, menu.image.relPath);
}

async function exportResultList() {
  if (listExporting.value) return;
  if (library.total === 0) {
    listExportNotice.value = "当前结果为空，没有可导出的元数据。";
    return;
  }
  const target = library.currentBatchTarget();
  const expected = library.total;
  const path = await pickSaveFile(
    `pixtrace-results-${new Date().toISOString().slice(0, 10)}.json`,
    [
      { name: "JSON", extensions: ["json"] },
      { name: "CSV", extensions: ["csv"] },
    ],
  );
  if (!path) return;
  const format = path.toLowerCase().endsWith(".csv") ? "csv" : "json";
  listExporting.value = true;
  listExportNotice.value = null;
  try {
    const file = await exportMetadataTarget(target, path, format);
    listExportNotice.value = `已导出 ${expected.toLocaleString()} 条元数据：${file}`;
  } catch (cause) {
    listExportNotice.value = `导出清单失败：${String(cause)}`;
  } finally {
    listExporting.value = false;
  }
}
</script>

<template>
  <section class="library-view">
    <EmptyState
      v-if="!store.workspace"
      title="打开一个工作目录"
      description="PixTrace 会扫描其中的 AI 生成图像，解析提示词与生成参数，支持提示词检索，并在目录内建立本地索引。"
    >
      <button
        class="button primary"
        :disabled="store.busy"
        @click="store.chooseWorkspace()"
      >
        选择目录
      </button>
    </EmptyState>

    <template v-else>
      <PromptGroupView v-if="library.viewMode === 'groups'" />
      <PromptAnalysisView v-else-if="library.viewMode === 'promptAnalysis'" />
      <DuplicateView v-else-if="library.viewMode === 'duplicates'" />
      <StatsView v-else-if="library.viewMode === 'stats'" />

      <template v-else>
        <div class="library-head">
          <div class="library-title-group">
            <h1 class="library-title">{{ title }}</h1>
            <span class="library-count">{{ total.toLocaleString() }} 张</span>
            <button
              v-if="library.promptHash"
              class="link-button library-clear"
              type="button"
              @click="library.showGroups()"
            >
              返回分组
            </button>
            <button
              v-if="library.isSearching"
              class="link-button library-clear"
              type="button"
              @click="library.clearSearch()"
            >
              清除搜索
            </button>
            <button
              v-if="library.isStatsDrilldown"
              class="link-button library-clear"
              type="button"
              @click="library.returnToStats()"
            >
              返回统计
            </button>
            <button
              v-else
              class="link-button library-clear"
              type="button"
              @click="library.showStats()"
            >
              查看统计
            </button>
            <button
              v-if="library.canReturnToPromptAnalysis"
              class="link-button library-clear"
              type="button"
              @click="library.returnToPromptAnalysis()"
            >
              返回提示词分析
            </button>
          </div>
          <span v-if="store.progress.running" class="library-index-note">
            {{ store.progress.phase }} ·
            {{ store.progress.done.toLocaleString() }} /
            {{ store.progress.total.toLocaleString() }}
          </span>
          <span
            v-else-if="store.progress.failed"
            class="library-index-note warning"
          >
            {{ store.progress.failed.toLocaleString() }} 个文件解析失败
          </span>
          <div class="selection-tools">
            <span v-if="selection.count" class="selection-inline-count">
              已选 {{ selection.count.toLocaleString() }}
            </span>
            <button
              class="link-button"
              type="button"
              :disabled="library.total === 0 || listExporting"
              @click="exportResultList"
            >
              {{ listExporting ? "导出清单中…" : "导出清单…" }}
            </button>
            <button
              class="link-button"
              type="button"
              :disabled="library.total === 0 || selection.allSelected"
              @click="selection.selectAll()"
            >
              全选
            </button>
            <button
              class="link-button"
              type="button"
              :disabled="selection.count === 0"
              @click="selection.selectNone()"
            >
              全不选
            </button>
            <button
              class="link-button"
              type="button"
              :disabled="library.total === 0"
              @click="selection.invert()"
            >
              反选
            </button>
          </div>
        </div>

        <div v-if="library.error" class="library-error">
          <span>{{ library.error }}</span>
          <button
            class="link-button"
            type="button"
            @click="library.clearError()"
          >
            关闭
          </button>
        </div>

        <div v-if="library.deleteNotice" class="library-notice">
          <span>{{ library.deleteNotice }}</span>
          <button
            class="link-button"
            type="button"
            @click="library.clearDeleteNotice()"
          >
            关闭
          </button>
        </div>

        <div v-if="library.searchWarnings.length" class="library-notice">
          <span>搜索提示：{{ library.searchWarnings.join("；") }}</span>
          <button
            class="link-button"
            type="button"
            @click="library.clearSearchWarnings()"
          >
            关闭
          </button>
        </div>

        <div v-if="listExportNotice" class="library-notice">
          <span>{{ listExportNotice }}</span>
          <button
            class="link-button"
            type="button"
            @click="listExportNotice = null"
          >
            关闭
          </button>
        </div>

        <div v-if="library.actionNotice" class="library-notice">
          <span>{{ library.actionNotice }}</span>
          <button
            class="link-button"
            type="button"
            @click="library.clearActionNotice()"
          >
            关闭
          </button>
        </div>

        <PromptGroupContext
          v-if="library.promptHash && library.activeGroup"
          :group="library.activeGroup"
          @back="library.showGroups()"
        />

        <VirtualImageGrid />
      </template>
    </template>

    <DetailOverlay v-if="library.detailOpen" />
    <SelectionActionBar v-if="library.viewMode === 'grid'" />
    <CompareOverlay v-if="compare.isOpen" />
    <ImageContextMenu
      v-if="library.contextMenu"
      :image="library.contextMenu.image"
      :x="library.contextMenu.x"
      :y="library.contextMenu.y"
      :selected-count="selection.count"
      :show-similar="true"
      @open="openContextImage"
      @favorite="favoriteFromMenu"
      @similar="similarFromMenu"
      @tag="tagFromMenu"
      @album="albumFromMenu"
      @export="exportFromMenu"
      @delete="requestDeleteFromMenu"
      @close="library.closeContextMenu()"
    />
    <ModalTransition :show="exportStore.isOpen">
      <ExportDialog />
    </ModalTransition>
    <ModalTransition :show="library.deleteTarget !== null">
      <DeleteImageDialog
        :label="library.deleteLabel"
        :count="library.deleteCount"
        :busy="library.deleting"
        :error="library.deleteError"
        :keep-label="library.deleteKeepLabel"
        @cancel="library.cancelDelete()"
        @confirm="library.confirmDelete"
      />
    </ModalTransition>
  </section>
</template>
