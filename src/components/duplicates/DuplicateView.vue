<script setup lang="ts">
import { computed, onMounted, ref, watch } from "vue";
import { formatBytes, thumbUrlFor, type DuplicateGroup, type DuplicateItem } from "@/api/backend";
import RatingStars from "@/components/common/RatingStars.vue";
import ImageContextMenu from "@/components/library/ImageContextMenu.vue";
import SelectionActionBar from "@/components/library/SelectionActionBar.vue";
import { useBatchStore } from "@/stores/batch";
import { useDuplicatesStore, type DuplicateTab } from "@/stores/duplicates";
import { useExportStore } from "@/stores/export";
import { useLibraryStore } from "@/stores/library";
import { useOrganizeStore } from "@/stores/organize";
import { useSelectionStore } from "@/stores/selection";
import { useWorkspaceStore } from "@/stores/workspace";

const duplicates = useDuplicatesStore();
const workspace = useWorkspaceStore();
const library = useLibraryStore();
const selection = useSelectionStore();
const exportStore = useExportStore();
const batch = useBatchStore();
const organize = useOrganizeStore();
const menu = ref<{ item: DuplicateItem; x: number; y: number } | null>(null);

const base = computed(() => workspace.appInfo?.protocolBase ?? "");
const tabs: { key: DuplicateTab; label: string; hint?: string }[] = [
  { key: "similar", label: "近似重复" },
  {
    key: "variant",
    label: "同词多 seed",
    hint: "同一正面提示词、不同 seed 的生成结果",
  },
  { key: "exact", label: "精确重复" },
];
const summaryText = computed(() => {
  const summary = duplicates.summary;
  if (!summary) return "";
  const parts = [
    `指纹 ${summary.fingerprinted.toLocaleString()} / ${summary.totalImages.toLocaleString()}`,
    `精确重复 ${summary.exactGroups.toLocaleString()} 组`,
    `变体 ${summary.variantGroups.toLocaleString()} 组`,
  ];
  if (summary.missing > 0) parts.push(`缺失 ${summary.missing.toLocaleString()}`);
  return parts.join(" · ");
});

function thumb(item: { id: number; mtimeNs: number }): string {
  return thumbUrlFor(base.value, item.id, item.mtimeNs, 160, workspace.cacheEpoch);
}

function toSummary(item: {
  id: number;
  relPath: string;
  fileSize: number;
  mtimeNs: number;
  width: number | null;
  height: number | null;
  parseStatus: string;
  modelName: string | null;
  stars: number | null;
}) {
  return {
    id: item.id,
    relPath: item.relPath,
    fileSize: item.fileSize,
    mtimeNs: item.mtimeNs,
    width: item.width,
    height: item.height,
    parseStatus: item.parseStatus,
    modelName: item.modelName,
    stars: item.stars,
  };
}

function openItem(item: Parameters<typeof toSummary>[0]) {
  library.openImage(toSummary(item));
}

function openItemWithModifier(item: Parameters<typeof toSummary>[0], event: MouseEvent) {
  if (event.ctrlKey || event.metaKey) {
    selection.toggle(item.id);
    return;
  }
  openItem(item);
}

function compareItems(items: { id: number }[]) {
  selection.set(items.slice(0, 4).map((item) => item.id));
  void library.openCompareSelection();
}

function exportItems(items: { id: number }[]) {
  if (items.length === 0) return;
  exportStore.openWithTarget(
    { mode: "ids", ids: items.map((item) => item.id) },
    items.length,
  );
}

function groupLabel(kind: string): string {
  return kind === "exact" ? "精确重复" : kind === "similar" ? "近似重复" : "同词多 seed";
}

function isKeep(group: DuplicateGroup, item: DuplicateItem): boolean {
  return duplicates.keepIdFor(group) === item.id;
}

function keepPath(group: DuplicateGroup): string {
  const keep = duplicates.keepIdFor(group);
  return group.items.find((item) => item.id === keep)?.relPath ?? "";
}

function deleteGroupDuplicates(group: DuplicateGroup) {
  const keep = duplicates.keepIdFor(group);
  const targets = group.items.map((item) => item.id).filter((id) => id !== keep);
  if (targets.length === 0) return;
  selection.set(targets);
  library.requestDeleteSelection({ keepLabel: keepPath(group) });
}

function changeTab(tab: DuplicateTab) {
  selection.clear();
  void duplicates.setTab(tab);
}

function clearSimilar() {
  selection.clear();
  duplicates.clearSimilar();
}

function openContextMenu(item: DuplicateItem, event: MouseEvent) {
  if (!selection.isSelected(item.id)) {
    selection.set([item.id]);
  }
  menu.value = { item, x: event.clientX, y: event.clientY };
}

function closeContextMenu() {
  menu.value = null;
}

function menuTarget() {
  return {
    target: library.currentBatchTarget(),
    count: Math.max(1, selection.count),
  };
}

function menuOpen() {
  const item = menu.value?.item;
  closeContextMenu();
  if (item) openItem(item);
}

function menuFavorite() {
  const item = menu.value?.item;
  if (!item) return;
  const context = menuTarget();
  closeContextMenu();
  if (context.count === 1) {
    void organize.toggleFavorite([item.id]);
    return;
  }
  void batch.setFavorite(context.target, true).then((result) => {
    if (result) {
      organize.markChanged();
      void library.refresh();
    }
  });
}

function menuTag() {
  const context = menuTarget();
  closeContextMenu();
  organize.openTagPickerTarget(context.target, context.count);
}

function menuAlbum() {
  const context = menuTarget();
  closeContextMenu();
  organize.openAlbumPickerTarget(context.target, context.count);
}

function menuExport() {
  const context = menuTarget();
  closeContextMenu();
  exportStore.openWithTarget(context.target, context.count);
}

function menuDelete() {
  const item = menu.value?.item;
  if (!item) return;
  closeContextMenu();
  if (selection.count > 0 && selection.isSelected(item.id)) {
    library.requestDeleteSelection();
  } else {
    library.requestDelete(toSummary(item));
  }
}

function menuSimilar() {
  const item = menu.value?.item;
  closeContextMenu();
  if (item) void duplicates.findSimilar(item.id, item.relPath);
}

async function initialize() {
  await duplicates.init();
  if ((duplicates.summary?.missing ?? 0) > 0) {
    void duplicates.scan(false);
  }
}

watch(
  () => library.revision,
  () => {
    if (library.viewMode !== "duplicates") return;
    void duplicates.refresh();
    void duplicates.scan(false);
  },
);

onMounted(() => {
  void initialize();
});
</script>

<template>
  <section class="duplicate-view">
    <div class="library-head">
      <div class="library-title-group">
        <h1 class="library-title">重复与相似</h1>
        <span class="library-count">{{ summaryText }}</span>
      </div>
      <div class="duplicate-actions">
        <button
          class="button ghost"
          type="button"
          :disabled="duplicates.running"
          @click="duplicates.scan(false)"
        >
          扫描缺失指纹
        </button>
        <button
          class="button ghost"
          type="button"
          :disabled="duplicates.running"
          @click="duplicates.scan(true)"
        >
          全部重算
        </button>
        <button
          class="button ghost"
          type="button"
          :disabled="duplicates.loading"
          @click="duplicates.refresh()"
        >
          刷新
        </button>
      </div>
    </div>

    <div v-if="duplicates.progress?.running" class="duplicate-progress">
      <span>{{ duplicates.progress.phase }}</span>
      <span class="batch-progress-track">
        <span
          class="batch-progress-fill"
          :style="{
            width: `${
              duplicates.progress.total
                ? Math.min(100, Math.round((duplicates.progress.done / duplicates.progress.total) * 100))
                : 0
            }%`,
          }"
        />
      </span>
      <span class="muted">
        {{ duplicates.progress.done.toLocaleString() }}
        <template v-if="duplicates.progress.total">
          / {{ duplicates.progress.total.toLocaleString() }}
        </template>
      </span>
      <button class="button ghost" type="button" @click="duplicates.cancel()">
        取消
      </button>
    </div>

    <div v-if="duplicates.error" class="library-error">
      <span>{{ duplicates.error }}</span>
    </div>

    <div v-if="duplicates.similarSource" class="duplicate-similar-panel">
      <div class="duplicate-similar-head">
        <div>
          <strong>与“{{ duplicates.similarSource.relPath }}”相似</strong>
          <span class="muted">
            · {{ duplicates.similarItems.length }} 张 · 汉明距离阈值 {{ duplicates.threshold }}
          </span>
        </div>
        <div class="duplicate-actions">
          <button
            class="button ghost"
            type="button"
            :disabled="duplicates.similarItems.length < 2"
            @click="compareItems(duplicates.similarItems)"
          >
            对比前 4 张
          </button>
          <button
            class="button ghost"
            type="button"
            :disabled="duplicates.similarItems.length === 0"
            @click="exportItems(duplicates.similarItems)"
          >
            导出结果…
          </button>
          <button class="link-button" type="button" @click="clearSimilar">
            清除
          </button>
        </div>
      </div>
      <div v-if="duplicates.similarLoading" class="grid-empty">
        <p class="muted">正在查找相似图片…</p>
      </div>
      <div v-else-if="duplicates.similarItems.length === 0" class="duplicate-empty">
        没有找到阈值范围内的相似图片。
      </div>
      <div v-else class="duplicate-items">
        <div
          v-for="item in duplicates.similarItems"
          :key="item.id"
          class="duplicate-item"
          @contextmenu.prevent.stop="openContextMenu(item, $event)"
        >
          <button class="duplicate-item-open" type="button" :title="item.relPath" @click="openItemWithModifier(item, $event)">
            <img :src="thumb(item)" :alt="item.relPath" loading="lazy" />
            <span>{{ item.relPath }}</span>
            <small v-if="item.distance !== null">距离 {{ item.distance }}</small>
          </button>
          <div class="duplicate-item-rating">
            <RatingStars :model-value="item.stars" readonly small />
          </div>
          <label class="duplicate-item-select" @click.stop>
            <input
              type="checkbox"
              :checked="selection.isSelected(item.id)"
              @change="selection.toggle(item.id)"
            />
          </label>
        </div>
      </div>
    </div>

    <div class="duplicate-tabs">
      <div class="segmented">
        <button
          v-for="item in tabs"
          :key="item.key"
          type="button"
          :class="{ active: duplicates.tab === item.key }"
          :title="item.hint"
          @click="changeTab(item.key)"
        >
          {{ item.label }}
        </button>
      </div>
      <label v-if="duplicates.tab === 'similar'" class="duplicate-threshold">
        <span>阈值</span>
        <input
          type="range"
          min="0"
          max="16"
          step="1"
          :value="duplicates.threshold"
          @input="duplicates.setThreshold(Number(($event.target as HTMLInputElement).value))"
        />
        <span>{{ duplicates.threshold }}</span>
      </label>
      <span
        v-if="duplicates.tab === 'variant'"
        class="duplicate-tab-hint"
      >
        同一正面提示词、不同 seed 的生成结果
      </span>
      <span class="duplicate-total">共 {{ duplicates.total.toLocaleString() }} 组</span>
    </div>

    <div v-if="duplicates.loading && duplicates.groups.length === 0" class="grid-empty">
      <p class="muted">正在计算重复与相似结果…</p>
    </div>
    <div v-else-if="duplicates.groups.length === 0" class="duplicate-empty">
      <div class="empty-mark" />
      <h2>没有找到{{ tabs.find((item) => item.key === duplicates.tab)?.label }}</h2>
      <p>可以尝试重新扫描指纹，或调整近似重复阈值。</p>
    </div>
    <div v-else class="duplicate-groups">
      <article
        v-for="group in duplicates.groups"
        :key="duplicates.groupKey(group)"
        class="duplicate-group"
      >
        <header class="duplicate-group-head">
          <div>
            <strong>{{ groupLabel(group.kind) }} · {{ group.count }} 张</strong>
            <span class="muted">
              占用 {{ formatBytes(group.totalBytes) }} · 可释放
              {{ formatBytes(group.reclaimableBytes) }}
            </span>
          </div>
          <div class="duplicate-actions">
            <button
              class="button ghost"
              type="button"
              :disabled="group.items.length < 2"
              @click="compareItems(group.items)"
            >
              对比前 4 张
            </button>
            <button class="button ghost" type="button" @click="exportItems(group.items)">
              导出组…
            </button>
            <button
              class="button danger"
              type="button"
              :disabled="group.items.length < 2"
              :title="`将保留：${keepPath(group)}`"
              @click="deleteGroupDuplicates(group)"
            >
              删除其余 {{ (group.count - 1).toLocaleString() }} 张…
            </button>
          </div>
        </header>
        <div class="duplicate-items">
          <div
            v-for="item in group.items.slice(0, 12)"
            :key="item.id"
            class="duplicate-item"
            :class="{ keep: isKeep(group, item) }"
            @contextmenu.prevent.stop="openContextMenu(item, $event)"
          >
            <button class="duplicate-item-open" type="button" :title="item.relPath" @click="openItemWithModifier(item, $event)">
              <img :src="thumb(item)" :alt="item.relPath" loading="lazy" />
              <span>{{ item.relPath }}</span>
              <small>
                <template v-if="isKeep(group, item)">保留项</template>
                <template v-else-if="item.distance !== null">距离 {{ item.distance }}</template>
                <template v-else>{{ item.stars ?? 0 }} ★</template>
              </small>
            </button>
            <div class="duplicate-item-rating">
              <RatingStars :model-value="item.stars" readonly small />
            </div>
            <label class="duplicate-item-select" @click.stop>
              <input
                type="checkbox"
                :checked="selection.isSelected(item.id)"
                @change="selection.toggle(item.id)"
              />
            </label>
            <label
              class="duplicate-item-keep-option"
              :class="{ active: isKeep(group, item) }"
              @click.stop
            >
              <input
                type="radio"
                :name="duplicates.groupKey(group)"
                :checked="isKeep(group, item)"
                @change="duplicates.setKeep(group, item.id)"
              />
              <span>
                {{
                  isKeep(group, item)
                    ? duplicates.isKeepOverridden(group)
                      ? "当前保留"
                      : "建议保留"
                    : "保留这张"
                }}
              </span>
            </label>
          </div>
          <span v-if="group.items.length > 12" class="duplicate-more">
            另有 {{ group.items.length - 12 }} 张
          </span>
        </div>
      </article>
      <button
        v-if="duplicates.hasMore"
        class="button ghost duplicate-load-more"
        type="button"
        :disabled="duplicates.loading"
        @click="duplicates.loadGroups(false)"
      >
        {{ duplicates.loading ? "加载中…" : "加载更多" }}
      </button>
    </div>
    <SelectionActionBar v-if="selection.count > 0" />
    <ImageContextMenu
      v-if="menu"
      :image="toSummary(menu.item)"
      :x="menu.x"
      :y="menu.y"
      :selected-count="Math.max(1, selection.count)"
      :show-similar="selection.count <= 1"
      @open="menuOpen"
      @favorite="menuFavorite"
      @tag="menuTag"
      @album="menuAlbum"
      @export="menuExport"
      @delete="menuDelete"
      @similar="menuSimilar"
      @close="closeContextMenu"
    />
  </section>
</template>
