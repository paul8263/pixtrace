<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { getStatsOverview, type StatsOverview } from "@/api/backend";
import { useLibraryStore } from "@/stores/library";
import { useWorkspaceStore } from "@/stores/workspace";
import {
  formatBytes,
  formatCount,
  formatRating,
  type StatsBarItem,
} from "@/utils/statsFormat";
import StatsBarList from "./StatsBarList.vue";
import StatsHeatmap from "./StatsHeatmap.vue";

const library = useLibraryStore();
const workspace = useWorkspaceStore();

const overview = ref<StatsOverview | null>(null);
const loading = ref(true);
const error = ref<string | null>(null);
const rootRef = ref<HTMLElement | null>(null);
let restoreScrollPending = true;

const STATUS_LABELS: Record<string, string> = {
  ok: "已解析",
  partial: "部分解析",
  no_meta: "无元数据",
  error: "解析失败",
  pending: "待解析",
};

async function loadOverview() {
  loading.value = true;
  error.value = null;
  try {
    overview.value = await getStatsOverview();
  } catch (cause) {
    error.value = String(cause);
  } finally {
    loading.value = false;
  }
}

function loadAll() {
  void loadOverview();
}

watch([loading, overview], ([isLoading, data]) => {
  if (!restoreScrollPending || isLoading || !data) return;
  restoreScrollPending = false;
  void nextTick(() => {
    if (rootRef.value) {
      rootRef.value.scrollTop = library.statsScrollTop;
    }
  });
});

onBeforeUnmount(() => {
  if (rootRef.value) {
    library.setStatsScrollTop(rootRef.value.scrollTop);
  }
});

watch(
  () => workspace.workspace?.root,
  () => {
    loadAll();
  },
);

const summaryCards = computed(() => {
  const data = overview.value;
  if (!data) return [];
  const parseErrors =
    data.parseStatuses.find((item) => item.name === "error")?.count ?? 0;
  return [
    { label: "图片总数", value: formatCount(data.totalImages) },
    {
      label: "已评级",
      value: `${formatCount(data.ratedImages)} / ${formatCount(data.totalImages)}`,
    },
    {
      label: "平均评分",
      value:
        data.averageRating === null
          ? "—"
          : `${formatRating(data.averageRating)} ★`,
    },
    { label: "原始图片占用", value: formatBytes(data.totalBytes) },
    { label: "解析失败", value: formatCount(parseErrors) },
  ];
});

const ratingRows = computed(() => {
  const data = overview.value;
  if (!data) return [];
  const counts = new Map(
    data.ratingDistribution.map((item) => [item.stars, item.count]),
  );
  const rows = [5, 4, 3, 2, 1].map((stars) => ({
    key: `stars-${stars}`,
    label: `${stars} 星`,
    count: counts.get(stars) ?? 0,
    action: () =>
      library.applyStatsFilter({
        rating: stars,
        term: `rating:${stars}`,
      }),
  }));
  rows.push({
    key: "unrated",
    label: "未评级",
    count: data.unratedImages,
    action: () =>
      library.applyStatsFilter({
        unrated: true,
        term: "rating:unrated",
      }),
  });
  const max = Math.max(1, ...rows.map((row) => row.count));
  const total = Math.max(1, data.totalImages);
  return rows.map((row) => ({
    ...row,
    width: `${Math.max(row.count > 0 ? 2 : 0, (row.count / max) * 100)}%`,
    percent: `${((row.count / total) * 100).toFixed(1)}%`,
  }));
});

function groupItems(
  groups: { name: string; count: number; averageRating: number | null; bytes: number }[],
  prefix: string,
): StatsBarItem[] {
  return groups.map((group) => ({
    key: `${prefix}:${group.name}`,
    label: group.name,
    count: group.count,
    averageRating: group.averageRating,
    bytes: group.bytes,
  }));
}

const modelItems = computed(() =>
  groupItems(overview.value?.models ?? [], "model"),
);
const samplerItems = computed(() =>
  groupItems(overview.value?.samplers ?? [], "sampler"),
);
const formatItems = computed(() =>
  groupItems(overview.value?.formats ?? [], "format"),
);
const parseStatusItems = computed<StatsBarItem[]>(() =>
  (overview.value?.parseStatuses ?? []).map((group) => ({
    key: group.name,
    label: STATUS_LABELS[group.name] ?? group.name,
    count: group.count,
    averageRating: group.averageRating,
    bytes: group.bytes,
  })),
);

function bucketItems(
  buckets: { label: string; count: number; averageRating: number | null; filter: string }[],
  prefix: string,
): StatsBarItem[] {
  return buckets.map((bucket) => ({
    key: `${prefix}:${bucket.label}`,
    label: bucket.label,
    count: bucket.count,
    averageRating: bucket.averageRating,
    bytes: 0,
    filter: bucket.filter,
  }));
}

const stepItems = computed(() =>
  bucketItems(overview.value?.steps ?? [], "steps"),
);
const cfgItems = computed(() => bucketItems(overview.value?.cfg ?? [], "cfg"));
const seedItems = computed(() =>
  bucketItems(overview.value?.seeds ?? [], "seed"),
);

const hasReturnTarget = computed(() => library.statsGridParams !== null);
const returnLabel = computed(() => {
  const count = library.statsGridCount;
  return count !== null && count !== undefined
    ? `查看筛选结果（${count.toLocaleString()} 张）`
    : "查看筛选结果";
});
const activeFilterKey = computed<string | null>(() => {
  const filter = library.statsLastFilter;
  if (!filter) return null;
  if (filter.model) return `model:${filter.model}`;
  if (filter.sampler) return `sampler:${filter.sampler}`;
  if (filter.formats?.length === 1) return `format:${filter.formats[0]}`;
  if (filter.parseStatuses?.length === 1) return filter.parseStatuses[0];
  if (filter.rating !== undefined) return `stars-${filter.rating}`;
  if (filter.unrated) return "unrated";
  if (filter.term) return filter.term;
  return null;
});
const activeFilterTerm = computed(() => library.statsLastFilter?.term ?? null);
const activeDate = computed(() => {
  const term = library.statsLastFilter?.term;
  return term?.startsWith("date:") ? term.slice(5) : null;
});

function selectModel(item: StatsBarItem) {
  if (item.label !== "未知") {
    library.applyStatsFilter({
      model: item.label,
      term: `model:${item.label}`,
    });
  }
}

function selectSampler(item: StatsBarItem) {
  if (item.label !== "未知") {
    library.applyStatsFilter({
      sampler: item.label,
      term: `sampler:${item.label}`,
    });
  }
}

function selectFormat(item: StatsBarItem) {
  if (item.label !== "未知") {
    library.applyStatsFilter({
      formats: [item.label],
      term: `format:${item.label}`,
    });
  }
}

function selectParseStatus(item: StatsBarItem) {
  if (item.key !== "未知") {
    library.applyStatsFilter({
      parseStatuses: [item.key],
      term: `status:${item.key}`,
    });
  }
}

function selectBucket(item: StatsBarItem) {
  if (item.filter) library.applyStatsFilter({ term: item.filter });
}

function selectDate(date: string) {
  library.applyStatsFilter({ term: `date:${date}` });
}

onMounted(loadAll);
</script>

<template>
  <section ref="rootRef" class="stats-view">
    <div class="library-head">
      <div class="library-title-group">
        <h1 class="library-title">统计与洞察</h1>
        <span class="library-count">全库统计</span>
      </div>
      <div class="stats-actions">
        <button
          v-if="hasReturnTarget"
          class="button ghost"
          type="button"
          @click="library.showGridFromStats()"
        >
          {{ returnLabel }}
        </button>
        <button
          class="button ghost"
          type="button"
          @click="library.showPromptAnalysis()"
        >
          提示词分析
        </button>
        <button
          class="button ghost"
          type="button"
          :disabled="loading"
          @click="loadAll"
        >
          {{ loading ? "统计中…" : "刷新统计" }}
        </button>
      </div>
    </div>

    <p class="stats-intro muted">
      统计整个工作目录，不随当前搜索或筛选变化；点击图表项会把对应条件应用到图片网格。
      时间分布使用文件修改时间，不是生成时间。
    </p>

    <div v-if="loading" class="stats-empty stats-loading">
      正在统计工作目录…
    </div>
    <div v-else-if="error" class="library-error">
      <span>{{ error }}</span>
    </div>

    <template v-else-if="overview">
      <div class="stats-summary-grid">
        <div
          v-for="card in summaryCards"
          :key="card.label"
          class="stats-summary-card"
        >
          <span class="stats-summary-label">{{ card.label }}</span>
          <strong class="stats-summary-value">{{ card.value }}</strong>
        </div>
      </div>

      <div class="stats-split">
        <section class="stats-card">
          <header class="stats-card-head">
            <div>
              <h2>评级分布</h2>
              <p>点击星级可筛选对应图片</p>
            </div>
          </header>
          <div class="stats-rating-list">
            <button
              v-for="row in ratingRows"
              :key="row.key"
              class="stats-rating-row"
              :class="{ active: activeFilterKey === row.key }"
              type="button"
              @click="row.action()"
            >
              <span class="stats-rating-label">{{ row.label }}</span>
              <span class="stats-rating-track">
                <span
                  class="stats-rating-fill"
                  :class="{ unrated: row.key === 'unrated' }"
                  :style="{ width: row.width }"
                />
              </span>
              <span class="stats-rating-count">{{ formatCount(row.count) }}</span>
              <span class="stats-rating-percent">{{ row.percent }}</span>
            </button>
          </div>
        </section>

        <StatsBarList
          title="解析状态"
          description="点击解析失败可快速定位问题文件"
          :items="parseStatusItems"
          empty-text="暂无解析记录"
          :active-key="activeFilterKey"
          :active-filter="activeFilterTerm"
          clickable
          @select="selectParseStatus"
        />
      </div>

      <div class="stats-two-column">
        <StatsBarList
          title="模型分布"
          description="点击模型筛选图片"
          :items="modelItems"
          empty-text="还没有解析出模型"
          :active-key="activeFilterKey"
          :active-filter="activeFilterTerm"
          show-bytes
          clickable
          @select="selectModel"
        />
        <StatsBarList
          title="采样器分布"
          description="点击采样器筛选图片"
          :items="samplerItems"
          empty-text="还没有解析出采样器"
          :active-key="activeFilterKey"
          :active-filter="activeFilterTerm"
          clickable
          @select="selectSampler"
        />
      </div>

      <StatsBarList
        title="格式与存储占用"
        description="点击格式筛选图片"
        :items="formatItems"
        empty-text="还没有图片格式信息"
        :active-key="activeFilterKey"
        :active-filter="activeFilterTerm"
        show-bytes
        clickable
        @select="selectFormat"
      />

      <StatsHeatmap
        :dates="overview.dates"
        :active-date="activeDate"
        @select="selectDate"
      />

      <div class="stats-three-column">
        <StatsBarList
          title="步数与评分"
          description="点击步数筛选图片"
          :items="stepItems"
          empty-text="还没有步数信息"
          :active-key="activeFilterKey"
          :active-filter="activeFilterTerm"
          clickable
          @select="selectBucket"
        />
        <StatsBarList
          title="CFG 与评分"
          description="点击 CFG 值筛选图片"
          :items="cfgItems"
          empty-text="还没有 CFG 信息"
          :active-key="activeFilterKey"
          :active-filter="activeFilterTerm"
          clickable
          @select="selectBucket"
        />
        <StatsBarList
          title="Seed 区间与评分"
          description="seed 是随机值，仅作分布探索"
          :items="seedItems"
          empty-text="还没有 seed 信息"
          :active-key="activeFilterKey"
          :active-filter="activeFilterTerm"
          clickable
          @select="selectBucket"
        />
      </div>
    </template>
  </section>
</template>
