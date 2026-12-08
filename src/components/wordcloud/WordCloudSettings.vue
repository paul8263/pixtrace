<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { expandPromptTerms } from "@/api/backend";
import {
  DEFAULT_WORD_CLOUD_CONFIG,
  RECOMMENDED_STOP_WORDS,
  normalizeStopWords,
  type WordCloudConfig,
} from "@/utils/wordCloudConfig";

const props = defineProps<{
  config: WordCloudConfig;
}>();

const emit = defineEmits<{
  (event: "save", config: WordCloudConfig): void;
  (event: "cancel"): void;
}>();

const limit = ref<WordCloudConfig["limit"]>(props.config.limit);
const minCount = ref(props.config.minCount);
const hideStopWords = ref(props.config.hideStopWords);
const stopWordsText = ref(props.config.stopWords.join("\n"));
const initialStopWords = props.config.stopWords.join("\n");

const lineCount = computed(
  () => stopWordsText.value.split(/\r?\n/).filter((line) => line.trim()).length,
);
const hasStopWords = computed(() => stopWordsText.value.trim().length > 0);
const previewCount = ref(0);
const stopStatus = computed(() => {
  if (!hasStopWords.value) {
    return `${lineCount.value} 行 · 将过滤 0 个词`;
  }
  if (!hideStopWords.value) {
    return `${lineCount.value} 行 · 已填写但未启用过滤`;
  }
  return `${lineCount.value} 行 · 将过滤 ${previewCount.value} 个词`;
});
let previewTimer: ReturnType<typeof setTimeout> | null = null;

function schedulePreview() {
  window.clearTimeout(previewTimer ?? undefined);
  const terms = normalizeStopWords(stopWordsText.value.split(/\r?\n/));
  if (terms.length === 0) {
    previewCount.value = 0;
    return;
  }
  previewTimer = window.setTimeout(async () => {
    try {
      previewCount.value = (await expandPromptTerms(terms)).length;
    } catch {
      previewCount.value = 0;
    }
  }, 250);
}

watch(
  stopWordsText,
  () => {
    // Editing the list means the user expects those words to be hidden.
    if (
      hasStopWords.value &&
      stopWordsText.value.trim() !== initialStopWords.trim()
    ) {
      hideStopWords.value = true;
    }
    schedulePreview();
  },
  { immediate: true },
);

function loadRecommended() {
  const recommended = RECOMMENDED_STOP_WORDS.join("\n");
  if (
    stopWordsText.value.trim() &&
    !window.confirm("替换当前常见词列表？当前内容不会保留。")
  ) {
    return;
  }
  stopWordsText.value = recommended;
}

function resetDefaults() {
  limit.value = DEFAULT_WORD_CLOUD_CONFIG.limit;
  minCount.value = DEFAULT_WORD_CLOUD_CONFIG.minCount;
  hideStopWords.value = DEFAULT_WORD_CLOUD_CONFIG.hideStopWords;
  stopWordsText.value = "";
}

function save() {
  const values = stopWordsText.value.split(/\r?\n/);
  emit("save", {
    limit: limit.value,
    minCount: Math.min(100, Math.max(1, Math.round(minCount.value || 1))),
    hideStopWords: hideStopWords.value,
    stopWords: normalizeStopWords(values),
  });
}

function cancel() {
  emit("cancel");
}

function onKeydown(event: KeyboardEvent) {
  if (event.key === "Escape") {
    event.preventDefault();
    cancel();
  }
}

onMounted(() => window.addEventListener("keydown", onKeydown));
onBeforeUnmount(() => {
  window.removeEventListener("keydown", onKeydown);
  window.clearTimeout(previewTimer ?? undefined);
});
</script>

<template>
  <div class="settings-backdrop" @click.self="cancel">
    <section
      class="settings-panel wordcloud-settings"
      role="dialog"
      aria-modal="true"
      aria-label="提示词分析选项"
    >
      <header class="settings-head">
        <h2>提示词分析选项</h2>
        <button
          class="settings-close"
          type="button"
          title="关闭（Esc）"
          @click="cancel"
        >
          ×
        </button>
      </header>

      <div class="settings-body">
        <div class="wordcloud-settings-grid">
          <label class="filter-field">
            <span class="filter-label">显示数量</span>
            <select v-model.number="limit" class="filter-select">
              <option :value="100">100</option>
              <option :value="150">150</option>
              <option :value="200">200</option>
              <option :value="300">300</option>
            </select>
          </label>
          <label class="filter-field">
            <span class="filter-label">最小出现次数</span>
            <input
              v-model.number="minCount"
              class="filter-input"
              type="number"
              min="1"
              max="100"
              step="1"
            />
          </label>
        </div>

        <label class="filter-check">
          <input v-model="hideStopWords" type="checkbox" />
          <span>隐藏常见词</span>
        </label>

        <div class="filter-field">
          <div class="wordcloud-stop-head">
            <span class="filter-label">常见词列表</span>
            <span
              class="muted wordcloud-stop-status"
              :class="{ warning: hasStopWords && !hideStopWords }"
            >
              {{ stopStatus }}
            </span>
          </div>
          <textarea
            v-model="stopWordsText"
            class="wordcloud-stop-words"
            rows="7"
            placeholder="每行一个词或短语，例如：&#10;best quality&#10;masterpiece"
          />
          <p class="muted wordcloud-settings-hint">
            修改列表会自动开启“隐藏常见词”；每行按检索分词规则展开后过滤，只影响词云和评分洞察的展示，不影响索引与搜索。
          </p>
        </div>

        <div class="wordcloud-settings-actions">
          <button class="button ghost" type="button" @click="loadRecommended">
            载入推荐列表
          </button>
          <button class="button ghost" type="button" @click="resetDefaults">
            恢复默认
          </button>
        </div>
      </div>

      <footer class="settings-foot">
        <button class="button ghost" type="button" @click="cancel">
          取消
        </button>
        <button class="button primary" type="button" @click="save">
          保存
        </button>
      </footer>
    </section>
  </div>
</template>
