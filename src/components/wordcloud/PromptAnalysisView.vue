<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import {
  getPromptTermAnalysis,
  type PromptTermInsight,
  type WordFrequency,
} from "@/api/backend";
import ModalTransition from "@/components/common/ModalTransition.vue";
import PromptInsightsTable from "@/components/stats/PromptInsightsTable.vue";
import WordCloudPanel from "@/components/wordcloud/WordCloudPanel.vue";
import WordCloudSettings from "@/components/wordcloud/WordCloudSettings.vue";
import { useLibraryStore } from "@/stores/library";
import { useWorkspaceStore } from "@/stores/workspace";
import {
  loadWordCloudConfig,
  saveWordCloudConfig,
  type WordCloudConfig,
} from "@/utils/wordCloudConfig";

const library = useLibraryStore();
const workspace = useWorkspaceStore();

const config = ref<WordCloudConfig>(loadWordCloudConfig());
const activeTab = computed({
  get: () => library.promptAnalysisTab,
  set: (value: "cloud" | "insights") => library.setPromptAnalysisTab(value),
});
const settingsOpen = ref(false);
const sort = computed({
  get: () => library.promptAnalysisSort,
  set: (value: "count" | "average" | "bayesian") =>
    library.setPromptAnalysisSort(value),
});
const notice = ref<string | null>(null);
let noticeTimer: ReturnType<typeof setTimeout> | null = null;

const cloudWords = ref<WordFrequency[]>([]);
const cloudLoading = ref(true);
const cloudError = ref<string | null>(null);
const hiddenCount = ref(0);
const insightItems = ref<PromptTermInsight[]>([]);
const insightsLoading = ref(false);
const insightsError = ref<string | null>(null);

let cloudRequest = 0;
let insightRequest = 0;

const stopWords = computed(() =>
  config.value.hideStopWords ? config.value.stopWords : [],
);

const summary = computed(() => {
  const count = cloudWords.value.length;
  return hiddenCount.value > 0
    ? `${count} 词 · 至少 ${config.value.minCount} 张 · 隐藏 ${hiddenCount.value} 个常见词`
    : `${count} 词 · 至少 ${config.value.minCount} 张`;
});

const sortedInsights = computed(() => {
  const result = [...insightItems.value];
  const score = (item: PromptTermInsight) => {
    if (sort.value === "count") return item.count;
    if (sort.value === "average") return item.averageRating ?? -1;
    return item.bayesianRating ?? -1;
  };
  result.sort(
    (left, right) =>
      score(right) - score(left) ||
      right.count - left.count ||
      left.term.localeCompare(right.term),
  );
  return result;
});

function analysisOptions(includeRatings: boolean) {
  return {
    limit: config.value.limit,
    minCount: config.value.minCount,
    stopWords: stopWords.value,
    includeRatings,
    priorWeight: 10,
  };
}

async function loadCloud() {
  const request = ++cloudRequest;
  cloudLoading.value = true;
  cloudError.value = null;
  try {
    const result = await getPromptTermAnalysis(analysisOptions(false));
    if (request !== cloudRequest) return;
    cloudWords.value = result.items.map((item) => ({
      term: item.term,
      count: item.count,
    }));
    hiddenCount.value = result.hiddenCount;
  } catch (cause) {
    if (request === cloudRequest) {
      cloudError.value = String(cause);
    }
  } finally {
    if (request === cloudRequest) {
      cloudLoading.value = false;
    }
  }
}

async function loadInsights() {
  const request = ++insightRequest;
  insightsLoading.value = true;
  insightsError.value = null;
  try {
    const result = await getPromptTermAnalysis(analysisOptions(true));
    if (request === insightRequest) {
      insightItems.value = result.items;
    }
  } catch (cause) {
    if (request === insightRequest) {
      insightsError.value = String(cause);
    }
  } finally {
    if (request === insightRequest) {
      insightsLoading.value = false;
    }
  }
}

function loadAll() {
  void loadCloud();
  void loadInsights();
}

async function saveSettings(next: WordCloudConfig) {
  config.value = next;
  saveWordCloudConfig(next);
  settingsOpen.value = false;
  loadAll();
}

function returnToGrid() {
  library.applyPromptAnalysisQuery();
}

function showNotice(message: string) {
  notice.value = message;
  window.clearTimeout(noticeTimer ?? undefined);
  noticeTimer = window.setTimeout(() => {
    notice.value = null;
  }, 1800);
}

function pickInsight(
  term: string,
  event: MouseEvent | KeyboardEvent,
) {
  event.preventDefault();
  const exclude = event.ctrlKey || event.metaKey;
  const action = library.addSearchTerm(term, exclude);
  if (action === "exists") {
    showNotice(exclude ? `已在排除词中：${term}` : `已在搜索中：${term}`);
  } else if (action === "replaced") {
    showNotice(exclude ? `已改为排除：${term}` : `已改为包含：${term}`);
  } else if (action === "added") {
    showNotice(exclude ? `已排除：${term}` : `已加入搜索：${term}`);
  }
}

watch(
  () => workspace.workspace?.root,
  () => {
    loadAll();
  },
);

onMounted(loadAll);
onBeforeUnmount(() => {
  window.clearTimeout(noticeTimer ?? undefined);
});
</script>

<template>
  <section class="prompt-analysis-view">
    <div class="library-head">
      <div class="library-title-group">
        <h1 class="library-title">提示词分析</h1>
        <span class="library-count">{{ summary }}</span>
      </div>
      <div class="wordcloud-actions">
        <button class="button ghost" type="button" @click="returnToGrid">
          查看图片
        </button>
        <button
          class="button ghost"
          type="button"
          :disabled="cloudLoading || insightsLoading"
          @click="loadAll"
        >
          {{ cloudLoading || insightsLoading ? "统计中…" : "刷新" }}
        </button>
        <button
          class="button ghost"
          type="button"
          title="显示数量、最小出现次数和常见词选项"
          @click="settingsOpen = true"
        >
          分析选项
        </button>
      </div>
    </div>

    <div class="prompt-analysis-tabs segmented" role="tablist">
      <button
        type="button"
        role="tab"
        :class="{ active: activeTab === 'cloud' }"
        :aria-selected="activeTab === 'cloud'"
        @click="activeTab = 'cloud'"
      >
        词云
      </button>
      <button
        type="button"
        role="tab"
        :class="{ active: activeTab === 'insights' }"
        :aria-selected="activeTab === 'insights'"
        @click="activeTab = 'insights'"
      >
        评分洞察
      </button>
    </div>

    <div class="prompt-analysis-body">
      <WordCloudPanel
        v-if="activeTab === 'cloud'"
        :words="cloudWords"
        :loading="cloudLoading"
        :error="cloudError"
      />
      <PromptInsightsTable
        v-else
        :items="sortedInsights"
        :loading="insightsLoading"
        :error="insightsError"
        :min-count="config.minCount"
        :limit="config.limit"
        :sort="sort"
        @sort-change="sort = $event"
        @select="pickInsight"
      />
    </div>

    <p v-if="notice" class="prompt-notice wordcloud-notice">{{ notice }}</p>

    <ModalTransition :show="settingsOpen">
      <WordCloudSettings
        :config="config"
        @save="saveSettings"
        @cancel="settingsOpen = false"
      />
    </ModalTransition>
  </section>
</template>
