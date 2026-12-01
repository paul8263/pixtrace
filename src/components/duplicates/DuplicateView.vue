<script setup lang="ts">
import { computed, onMounted, watch } from "vue";
import { formatBytes, thumbUrlFor } from "@/api/backend";
import { useDuplicatesStore, type DuplicateTab } from "@/stores/duplicates";
import { useExportStore } from "@/stores/export";
import { useLibraryStore } from "@/stores/library";
import { useSelectionStore } from "@/stores/selection";
import { useWorkspaceStore } from "@/stores/workspace";

const duplicates = useDuplicatesStore();
const workspace = useWorkspaceStore();
const library = useLibraryStore();
const selection = useSelectionStore();
const exportStore = useExportStore();

const base = computed(() => workspace.appInfo?.protocolBase ?? "");
const tabs: { key: DuplicateTab; label: string }[] = [
  { key: "exact", label: "精确重复" },
  { key: "similar", label: "近似重复" },
  { key: "variant", label: "提示词变体" },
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

function deleteDuplicates(ids: number[], keepId: number) {
  const targets = ids.filter((id) => id !== keepId);
  if (targets.length === 0) return;
  selection.set(targets);
  library.requestDeleteSelection();
}

function groupLabel(kind: string): string {
  return kind === "exact" ? "精确重复" : kind === "similar" ? "近似重复" : "提示词变体";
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
          <button class="link-button" type="button" @click="duplicates.clearSimilar()">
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
        <button
          v-for="item in duplicates.similarItems"
          :key="item.id"
          class="duplicate-item"
          type="button"
          :title="item.relPath"
          @click="openItem(item)"
        >
          <img :src="thumb(item)" :alt="item.relPath" loading="lazy" />
          <span>{{ item.relPath }}</span>
          <small v-if="item.distance !== null">距离 {{ item.distance }}</small>
        </button>
      </div>
    </div>

    <div class="duplicate-tabs">
      <div class="segmented">
        <button
          v-for="item in tabs"
          :key="item.key"
          type="button"
          :class="{ active: duplicates.tab === item.key }"
          @click="duplicates.setTab(item.key)"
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
        :key="`${group.kind}:${group.key}:${group.keepId}`"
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
              @click="deleteDuplicates(group.items.map((item) => item.id), group.keepId)"
            >
              删除重复项…
            </button>
          </div>
        </header>
        <div class="duplicate-items">
          <button
            v-for="item in group.items.slice(0, 12)"
            :key="item.id"
            class="duplicate-item"
            :class="{ keep: item.id === group.keepId }"
            type="button"
            :title="item.relPath"
            @click="openItem(item)"
          >
            <img :src="thumb(item)" :alt="item.relPath" loading="lazy" />
            <span>{{ item.relPath }}</span>
            <small>
              <template v-if="item.id === group.keepId">建议保留</template>
              <template v-else-if="item.distance !== null">距离 {{ item.distance }}</template>
              <template v-else>{{ item.stars ?? 0 }} ★</template>
            </small>
          </button>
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
  </section>
</template>
