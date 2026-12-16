<script setup lang="ts">
import { computed } from "vue";
import { useRouter } from "vue-router";
import type { SavedQueryInfo, SearchParams } from "@/api/backend";
import { useGroupsStore } from "@/stores/groups";
import { useLibraryStore } from "@/stores/library";
import { useOrganizeStore } from "@/stores/organize";
import { useWorkspaceStore } from "@/stores/workspace";

const store = useWorkspaceStore();
const library = useLibraryStore();
const groups = useGroupsStore();
const organize = useOrganizeStore();
const router = useRouter();

const count = computed(() => store.workspace?.imageCount ?? 0);
const modeLabel = computed(() =>
  store.appInfo?.mode === "portable" ? "便携版" : "安装版",
);

const ratingRows = [5, 4, 3, 2, 1];

const formatOptions = [
  { value: "png", label: "PNG" },
  { value: "jpg", label: "JPEG" },
  { value: "webp", label: "WebP" },
];

const statusOptions = [
  { value: "ok", label: "已解析" },
  { value: "partial", label: "部分解析" },
  { value: "no_meta", label: "无元数据" },
  { value: "error", label: "解析失败" },
];

const allActive = computed(
  () =>
    library.viewMode === "grid" &&
    !library.promptHash &&
    !library.isSearching,
);
const groupsActive = computed(() => library.viewMode === "groups");
const wordCloudActive = computed(
  () => library.viewMode === "promptAnalysis",
);
const duplicatesActive = computed(() => library.viewMode === "duplicates");
const statsActive = computed(() => library.viewMode === "stats");
const favoriteActive = computed(
  () => library.viewMode === "grid" && library.favoriteOnly,
);

const modelValue = computed({
  get: () => library.model ?? "",
  set: (value: string) => library.setModel(value || null),
});

const samplerValue = computed({
  get: () => library.sampler ?? "",
  set: (value: string) => library.setSampler(value || null),
});

const workflowValue = computed({
  get: () => library.hasWorkflow,
  set: (value: boolean) => library.setHasWorkflow(value),
});

function ratingCount(stars: number): number {
  return library.ratingMode === "min"
    ? (library.filterOptions.starsMin[stars - 1] ?? 0)
    : (library.filterOptions.starsExact[stars - 1] ?? 0);
}

function goLibrary() {
  void router.push("/library");
}

function showAll() {
  goLibrary();
  library.showAll();
}

function showGroups() {
  goLibrary();
  library.showGroups();
}

function showPromptAnalysis() {
  goLibrary();
  library.showPromptAnalysis();
}

function showDuplicates() {
  goLibrary();
  library.showDuplicates();
}

function showStats() {
  goLibrary();
  library.showStats();
}

function showFavorite() {
  goLibrary();
  library.showFavorite();
}

function applyAlbum(id: number) {
  goLibrary();
  library.setAlbumFilter(id);
}

function applySavedQuery(query: SavedQueryInfo) {
  goLibrary();
  library.applySavedQuery(query);
}

function applyHistory(params: SearchParams) {
  goLibrary();
  library.applySearchHistoryEntry(params);
}

function historyLabel(params: SearchParams): string {
  return params.query?.trim() || "筛选条件";
}

function newAlbum() {
  organize.openAlbumCreate();
}

function renameAlbum(id: number, name: string) {
  organize.openAlbumEdit(id, name);
}

function removeAlbum(id: number, name: string) {
  if (!window.confirm(`删除相册“${name}”？图片本身不会被删除。`)) return;
  if (library.albumId === id) library.setAlbumFilter(null);
  void organize.deleteAlbum(id);
}

function removeSavedQuery(id: number, name: string) {
  if (!window.confirm(`删除“${name}”？`)) return;
  if (library.activeSavedQueryId === id) {
    library.clearSearch();
  }
  void organize.deleteSavedQuery(id);
}

function renameSavedQuery(id: number) {
  organize.editSavedQuery(id);
}

function saveCurrentSearch() {
  goLibrary();
  organize.openSavedQuery();
}

function showUnrated() {
  goLibrary();
  library.showUnrated();
}

function showRating(stars: number) {
  goLibrary();
  library.showRating(stars);
}

function toggleLora(name: string, checked: boolean) {
  const next = new Set(library.loras);
  if (checked) next.add(name);
  else next.delete(name);
  library.setLoras([...next]);
}

function toggleFormat(value: string, checked: boolean) {
  const next = new Set(library.formats);
  if (checked) next.add(value);
  else next.delete(value);
  library.setFormats([...next]);
}

function toggleStatus(value: string, checked: boolean) {
  const next = new Set(library.parseStatuses);
  if (checked) next.add(value);
  else next.delete(value);
  library.setParseStatuses([...next]);
}

function numberValue(event: Event): number | null {
  const raw = (event.target as HTMLInputElement).value.trim();
  if (!raw) return null;
  const value = Number(raw);
  return Number.isFinite(value) && value >= 0 ? Math.round(value) : null;
}

function decimalValue(event: Event): number | null {
  const raw = (event.target as HTMLInputElement).value.trim();
  if (!raw) return null;
  const value = Number(raw);
  return Number.isFinite(value) && value >= 0 ? value : null;
}

function dateValue(event: Event): string | null {
  return (event.target as HTMLInputElement).value || null;
}
</script>

<template>
  <aside class="sidebar">
    <div class="nav-group">
      <button
        class="nav-item"
        :class="{ active: allActive }"
        type="button"
        @click="showAll"
      >
        <span>全部图片</span>
        <span class="nav-count">{{ count }}</span>
      </button>
      <button
        class="nav-item"
        :class="{ active: favoriteActive }"
        type="button"
        @click="showFavorite"
      >
        <span>收藏</span>
        <span class="nav-count">{{ organize.favoriteCount }}</span>
      </button>
    </div>

    <section class="sidebar-section rating-section">
      <div class="section-title sidebar-section-head rating-section-head">
        <span>评级</span>
        <div class="segmented rating-mode-toggle">
          <button
            type="button"
            :class="{ active: library.ratingMode === 'min' }"
            @click="library.setRatingMode('min')"
          >
            至少
          </button>
          <button
            type="button"
            :class="{ active: library.ratingMode === 'exact' }"
            @click="library.setRatingMode('exact')"
          >
            等于
          </button>
        </div>
      </div>

      <div class="nav-group rating-nav-list">
        <button
          class="nav-item"
          :class="{ active: library.unrated }"
          type="button"
          @click="showUnrated"
        >
          <span>未评级</span>
          <span class="nav-count">{{ library.filterOptions.unrated }}</span>
        </button>

        <button
          v-for="stars in ratingRows"
          :key="stars"
          class="nav-item rating-nav-item"
          :class="{ active: library.rating === stars }"
          type="button"
          :title="
            library.ratingMode === 'min'
              ? `至少 ${stars} 星`
              : `恰好 ${stars} 星`
          "
          :aria-label="
            library.ratingMode === 'min'
              ? `至少 ${stars} 星`
              : `恰好 ${stars} 星`
          "
          @click="showRating(stars)"
        >
          <span class="rating-nav-label">
            <span class="rating-nav-filled">{{ "★".repeat(stars) }}</span>
            <span class="rating-nav-empty">{{ "☆".repeat(5 - stars) }}</span>
            <span v-if="library.ratingMode === 'min'" class="rating-nav-plus">
              +
            </span>
          </span>
          <span class="nav-count">{{ ratingCount(stars) }}</span>
        </button>
      </div>
    </section>

    <div class="nav-group">
      <button
        class="nav-item"
        :class="{ active: groupsActive }"
        type="button"
        @click="showGroups"
      >
        <span>提示词分组</span>
        <span v-if="groups.total" class="nav-count">{{ groups.total }}</span>
      </button>
      <button
        class="nav-item"
        :class="{ active: wordCloudActive }"
        type="button"
        @click="showPromptAnalysis"
      >
        <span>提示词分析</span>
      </button>
      <button
        class="nav-item"
        :class="{ active: duplicatesActive }"
        type="button"
        @click="showDuplicates"
      >
        <span>重复与相似</span>
      </button>
      <button
        class="nav-item"
        :class="{ active: statsActive }"
        type="button"
        @click="showStats"
      >
        <span>统计与洞察</span>
      </button>
    </div>

    <div v-if="organize.error" class="sidebar-error">
      <span>{{ organize.error }}</span>
      <button
        class="link-button"
        type="button"
        @click="organize.clearError()"
      >
        关闭
      </button>
    </div>

    <div class="sidebar-section">
      <div class="section-title sidebar-section-head">
        <span>相册</span>
        <button class="link-button" type="button" @click="newAlbum">新建</button>
      </div>
      <div v-if="organize.albums.length === 0" class="sidebar-placeholder">
        还没有相册
      </div>
      <div v-else class="sidebar-collection-list">
        <div
          v-for="album in organize.albums"
          :key="album.id"
          class="sidebar-collection-row"
          :class="{ active: library.albumId === album.id }"
        >
          <button
            class="sidebar-collection-main"
            type="button"
            :title="album.name"
            @click="applyAlbum(album.id)"
          >
            <span class="sidebar-collection-name">{{ album.name }}</span>
            <span class="nav-count">{{ album.count }}</span>
          </button>
          <button
            class="sidebar-mini"
            type="button"
            title="修改相册"
            @click.stop="renameAlbum(album.id, album.name)"
          >
            ✎
          </button>
          <button
            class="sidebar-mini danger"
            type="button"
            title="删除相册"
            @click.stop="removeAlbum(album.id, album.name)"
          >
            ×
          </button>
        </div>
      </div>
    </div>

    <div class="sidebar-section">
      <div class="section-title sidebar-section-head">
        <span>标签</span>
        <button
          class="link-button"
          type="button"
          @click="organize.openTagManager()"
        >
          管理
        </button>
      </div>
      <div v-if="library.tagIds.length > 1" class="segmented tag-filter-mode">
        <button
          type="button"
          :class="{ active: library.tagMode === 'any' }"
          @click="library.setTagMode('any')"
        >
          任一
        </button>
        <button
          type="button"
          :class="{ active: library.tagMode === 'all' }"
          @click="library.setTagMode('all')"
        >
          全部
        </button>
      </div>
      <div v-if="organize.tags.length === 0" class="sidebar-placeholder">
        还没有标签
      </div>
      <div v-else class="tag-filter-list">
        <button
          v-for="tag in organize.tags"
          :key="tag.id"
          class="nav-item tag-nav-item"
          :class="{ active: library.tagIds.includes(tag.id) }"
          type="button"
          @click="library.toggleTagFilter(tag.id)"
        >
          <span class="tag-color-dot" :class="`tag-color-${tag.color}`" />
          <span class="tag-nav-name">{{ tag.name }}</span>
          <span class="nav-count">{{ tag.count }}</span>
        </button>
      </div>
    </div>

    <div class="sidebar-section">
      <div class="section-title sidebar-section-head">
        <span>智能相册</span>
        <button
          class="link-button"
          type="button"
          @click="saveCurrentSearch"
        >
          保存当前
        </button>
      </div>
      <div v-if="organize.smartAlbums.length === 0" class="sidebar-placeholder">
        保存当前搜索后可固定到这里
      </div>
      <div v-else class="sidebar-collection-list">
        <div
          v-for="query in organize.smartAlbums"
          :key="query.id"
          class="sidebar-collection-row"
          :class="{ active: library.activeSavedQueryId === query.id }"
        >
          <button
            class="sidebar-collection-main"
            type="button"
            :title="query.name"
            @click="applySavedQuery(query)"
          >
            <span class="sidebar-collection-name">{{ query.name }}</span>
          </button>
          <button
            class="sidebar-mini"
            type="button"
            title="修改"
            @click.stop="renameSavedQuery(query.id)"
          >
            ✎
          </button>
          <button
            class="sidebar-mini danger"
            type="button"
            title="删除"
            @click.stop="removeSavedQuery(query.id, query.name)"
          >
            ×
          </button>
        </div>
      </div>
    </div>

    <div v-if="organize.savedSearches.length" class="sidebar-section">
      <div class="section-title">保存的搜索</div>
      <div class="sidebar-collection-list">
        <div
          v-for="query in organize.savedSearches"
          :key="query.id"
          class="sidebar-collection-row"
          :class="{ active: library.activeSavedQueryId === query.id }"
        >
          <button
            class="sidebar-collection-main"
            type="button"
            :title="query.name"
            @click="applySavedQuery(query)"
          >
            <span class="sidebar-collection-name">{{ query.name }}</span>
          </button>
          <button
            class="sidebar-mini"
            type="button"
            title="修改"
            @click.stop="renameSavedQuery(query.id)"
          >
            ✎
          </button>
          <button
            class="sidebar-mini danger"
            type="button"
            title="删除"
            @click.stop="removeSavedQuery(query.id, query.name)"
          >
            ×
          </button>
        </div>
      </div>
    </div>

    <div v-if="library.searchHistory.length" class="sidebar-section">
      <div class="section-title sidebar-section-head">
        <span>最近搜索</span>
        <button
          class="link-button"
          type="button"
          @click="library.clearSearchHistory()"
        >
          清除
        </button>
      </div>
      <div class="search-history-list">
        <button
          v-for="(entry, index) in library.searchHistory"
          :key="`${index}-${entry.query ?? ''}`"
          class="nav-item history-item"
          type="button"
          :title="entry.query || '筛选条件'"
          @click="applyHistory(entry)"
        >
          <span class="history-label">{{ historyLabel(entry) }}</span>
        </button>
      </div>
    </div>

    <div class="sidebar-section">
      <div class="section-title">筛选</div>

      <label class="filter-field">
        <span class="filter-label">模型</span>
        <select v-model="modelValue" class="filter-select">
          <option value="">全部模型</option>
          <option
            v-for="item in library.filterOptions.models"
            :key="item"
            :value="item"
          >
            {{ item }}
          </option>
        </select>
      </label>

      <label class="filter-field">
        <span class="filter-label">采样器</span>
        <select v-model="samplerValue" class="filter-select">
          <option value="">全部采样器</option>
          <option
            v-for="item in library.filterOptions.samplers"
            :key="item"
            :value="item"
          >
            {{ item }}
          </option>
        </select>
      </label>

      <label class="filter-check">
        <input v-model="workflowValue" type="checkbox" />
        <span>仅含工作流</span>
      </label>

      <details class="filter-details">
        <summary>更多筛选</summary>
        <div class="filter-details-body">
          <div class="filter-field">
            <span class="filter-label">LoRA</span>
            <div
              v-if="library.filterOptions.loras.length"
              class="filter-multi"
            >
              <label
                v-for="name in library.filterOptions.loras"
                :key="name"
                class="filter-check compact"
                :title="name"
              >
                <input
                  type="checkbox"
                  :checked="library.loras.includes(name)"
                  @change="
                    toggleLora(
                      name,
                      ($event.target as HTMLInputElement).checked,
                    )
                  "
                />
                <span>{{ name }}</span>
              </label>
            </div>
            <span v-else class="filter-hint">暂无 LoRA</span>
          </div>

          <div class="filter-field">
            <span class="filter-label">格式</span>
            <div class="filter-multi horizontal">
              <label
                v-for="option in formatOptions"
                :key="option.value"
                class="filter-check"
              >
                <input
                  type="checkbox"
                  :checked="library.formats.includes(option.value)"
                  @change="
                    toggleFormat(
                      option.value,
                      ($event.target as HTMLInputElement).checked,
                    )
                  "
                />
                <span>{{ option.label }}</span>
              </label>
            </div>
          </div>

          <div class="filter-field">
            <span class="filter-label">解析状态</span>
            <div class="filter-multi horizontal">
              <label
                v-for="option in statusOptions"
                :key="option.value"
                class="filter-check"
              >
                <input
                  type="checkbox"
                  :checked="library.parseStatuses.includes(option.value)"
                  @change="
                    toggleStatus(
                      option.value,
                      ($event.target as HTMLInputElement).checked,
                    )
                  "
                />
                <span>{{ option.label }}</span>
              </label>
            </div>
          </div>

          <div class="filter-grid">
            <label class="filter-field">
              <span class="filter-label">开始日期</span>
              <input
                class="filter-input"
                type="date"
                :value="library.dateFrom ?? ''"
                @change="library.setDateFrom(dateValue($event))"
              />
            </label>
            <label class="filter-field">
              <span class="filter-label">结束日期</span>
              <input
                class="filter-input"
                type="date"
                :value="library.dateTo ?? ''"
                @change="library.setDateTo(dateValue($event))"
              />
            </label>
          </div>

          <div class="filter-grid">
            <label class="filter-field">
              <span class="filter-label">最小宽</span>
              <input
                class="filter-input"
                type="number"
                min="0"
                :value="library.widthMin ?? ''"
                @change="library.setWidthMin(numberValue($event))"
              />
            </label>
            <label class="filter-field">
              <span class="filter-label">最大宽</span>
              <input
                class="filter-input"
                type="number"
                min="0"
                :value="library.widthMax ?? ''"
                @change="library.setWidthMax(numberValue($event))"
              />
            </label>
            <label class="filter-field">
              <span class="filter-label">最小高</span>
              <input
                class="filter-input"
                type="number"
                min="0"
                :value="library.heightMin ?? ''"
                @change="library.setHeightMin(numberValue($event))"
              />
            </label>
            <label class="filter-field">
              <span class="filter-label">最大高</span>
              <input
                class="filter-input"
                type="number"
                min="0"
                :value="library.heightMax ?? ''"
                @change="library.setHeightMax(numberValue($event))"
              />
            </label>
          </div>

          <div class="filter-grid">
            <label class="filter-field">
              <span class="filter-label">最小步数</span>
              <input
                class="filter-input"
                type="number"
                min="0"
                :value="library.stepsMin ?? ''"
                @change="library.setStepsMin(numberValue($event))"
              />
            </label>
            <label class="filter-field">
              <span class="filter-label">最大步数</span>
              <input
                class="filter-input"
                type="number"
                min="0"
                :value="library.stepsMax ?? ''"
                @change="library.setStepsMax(numberValue($event))"
              />
            </label>
            <label class="filter-field">
              <span class="filter-label">最小 CFG</span>
              <input
                class="filter-input"
                type="number"
                min="0"
                step="0.1"
                :value="library.cfgMin ?? ''"
                @change="library.setCfgMin(decimalValue($event))"
              />
            </label>
            <label class="filter-field">
              <span class="filter-label">最大 CFG</span>
              <input
                class="filter-input"
                type="number"
                min="0"
                step="0.1"
                :value="library.cfgMax ?? ''"
                @change="library.setCfgMax(decimalValue($event))"
              />
            </label>
          </div>
        </div>
      </details>

      <button
        v-if="library.hasFilters"
        class="link-button filter-clear"
        type="button"
        @click="library.clearFilters()"
      >
        清除筛选
      </button>

      <div
        v-if="
          !library.filterOptions.models.length &&
          !library.filterOptions.samplers.length
        "
        class="sidebar-placeholder"
      >
        索引完成后可筛选模型与采样器
      </div>
    </div>

    <div class="sidebar-footer">
      <div class="section-title">运行模式</div>
      <div class="mode-badge">{{ modeLabel }}</div>
    </div>
  </aside>
</template>
