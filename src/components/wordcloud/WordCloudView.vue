<script setup lang="ts">
import CloudLayout from "d3-cloud";
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import {
  expandPromptTerms,
  getPromptWordFrequencies,
  type WordFrequency,
} from "@/api/backend";
import WordCloudSettings from "@/components/wordcloud/WordCloudSettings.vue";
import ModalTransition from "@/components/common/ModalTransition.vue";
import { useLibraryStore } from "@/stores/library";
import { queryTermState } from "@/utils/searchQuery";
import {
  loadWordCloudConfig,
  saveWordCloudConfig,
  type WordCloudConfig,
} from "@/utils/wordCloudConfig";

interface CloudWord {
  text: string;
  count: number;
  size: number;
  rotate: number;
}

interface RenderWord extends CloudWord {
  x: number;
  y: number;
}

const FONT_FAMILY = "Segoe UI, Microsoft YaHei, sans-serif";

const library = useLibraryStore();
const container = ref<HTMLDivElement | null>(null);
const config = ref<WordCloudConfig>(loadWordCloudConfig());
const frequencies = ref<WordFrequency[]>([]);
const stopTerms = ref<string[]>([]);
const placed = ref<RenderWord[]>([]);
const loading = ref(true);
const error = ref<string | null>(null);
const notice = ref<string | null>(null);
const settingsOpen = ref(false);
const width = ref(800);
const height = ref(520);

const stopSet = computed(() => new Set(stopTerms.value));
const filteredWords = computed(() => {
  const stopWords = stopSet.value;
  return frequencies.value
    .filter((word) => word.count >= config.value.minCount)
    .filter(
      (word) => !config.value.hideStopWords || !stopWords.has(word.term),
    )
    .slice(0, config.value.limit);
});
const topWords = computed(() => filteredWords.value.slice(0, 50));
const hiddenCount = computed(() => {
  if (!config.value.hideStopWords) return 0;
  const stopWords = stopSet.value;
  return frequencies.value.filter(
    (word) => word.count >= config.value.minCount && stopWords.has(word.term),
  ).length;
});
const summary = computed(() => {
  return hiddenCount.value > 0
    ? `${filteredWords.value.length} 词 · 至少 ${config.value.minCount} 张 · 隐藏 ${hiddenCount.value} 个常见词`
    : `${filteredWords.value.length} 词 · 至少 ${config.value.minCount} 张`;
});

const palette = [
  "var(--accent)",
  "var(--cloud-teal)",
  "var(--cloud-amber)",
  "var(--cloud-violet)",
  "var(--cloud-rose)",
  "var(--cloud-blue)",
];

let resizeObserver: ResizeObserver | null = null;
let renderTimer: ReturnType<typeof setTimeout> | null = null;
let noticeTimer: ReturnType<typeof setTimeout> | null = null;

function hashTerm(term: string): number {
  let hash = 0;
  for (const char of term) {
    hash = (hash * 31 + char.charCodeAt(0)) >>> 0;
  }
  return hash;
}

function wordColor(term: string): string {
  const state = queryTermState(library.query, term);
  if (state === "positive") return "var(--accent)";
  if (state === "negative") return "var(--danger)";
  return palette[hashTerm(term) % palette.length];
}

function isCjk(term: string): boolean {
  return /[㐀-鿿぀-ヿ가-힯]/.test(term);
}

function seededRandom(seed: number): () => number {
  let value = seed >>> 0;
  return () => {
    value = (value + 0x6d2b79f5) >>> 0;
    let t = value;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

function measure() {
  const element = container.value;
  if (!element) return;
  width.value = Math.max(240, element.clientWidth);
  height.value = Math.max(260, element.clientHeight);
}

function scheduleRender() {
  window.clearTimeout(renderTimer ?? undefined);
  renderTimer = window.setTimeout(renderCloud, 160);
}

function renderCloud() {
  window.clearTimeout(renderTimer ?? undefined);
  renderTimer = null;
  const words = filteredWords.value;
  if (!container.value || words.length === 0) {
    placed.value = [];
    return;
  }
  measure();
  const counts = words.map((word) => word.count);
  const min = Math.min(...counts);
  const max = Math.max(...counts);
  const range = Math.max(1, max - min);
  const cloudWords: CloudWord[] = words.map((word) => {
    const ratio =
      max === min
        ? 0.5
        : Math.log(Math.max(1, word.count - min + 1)) / Math.log(range + 1);
    return {
      text: word.term,
      count: word.count,
      size: Math.round(14 + ratio * 50),
      rotate: isCjk(word.term) || hashTerm(word.term) % 11 !== 0 ? 0 : -90,
    };
  });

  const layout = new CloudLayout()
    .size([width.value, height.value])
    .random(seededRandom(42))
    .overflow(false)
    .strategy("archimedean");
  const sprites = [...cloudWords]
    .sort((left, right) => right.size - left.size)
    .map((word) =>
      layout.getSprite(word.text, {
        size: word.size,
        datum: word,
        font: FONT_FAMILY,
        weight: 600,
        padding: 5,
        rotate: word.rotate,
      }),
    )
    .filter((sprite) => sprite !== null);

  const result: RenderWord[] = [];
  for (const sprite of sprites) {
    const word = layout.place(sprite);
    if (word) {
      result.push({ ...word.datum, x: word.x, y: word.y });
    }
  }
  placed.value = result;
}

async function loadData() {
  loading.value = true;
  error.value = null;
  try {
    const words = await getPromptWordFrequencies(5000);
    frequencies.value = words;
    await refreshStopTerms();
  } catch (cause) {
    error.value = String(cause);
  } finally {
    loading.value = false;
    await nextTick();
    observeContainer();
    measure();
    renderCloud();
  }
}

function observeContainer() {
  if (!resizeObserver) return;
  resizeObserver.disconnect();
  if (container.value) resizeObserver.observe(container.value);
}

async function refreshStopTerms() {
  stopTerms.value = config.value.stopWords.length
    ? await expandPromptTerms(config.value.stopWords)
    : [];
}

function showNotice(message: string) {
  notice.value = message;
  window.clearTimeout(noticeTimer ?? undefined);
  noticeTimer = window.setTimeout(() => {
    notice.value = null;
  }, 1800);
}

function pick(event: MouseEvent | KeyboardEvent, term: string) {
  const selection = window.getSelection();
  if (selection && !selection.isCollapsed && selection.toString().trim()) {
    return;
  }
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

function onWordKeydown(event: KeyboardEvent, term: string) {
  if (event.key === "Enter" || event.key === " ") {
    pick(event, term);
  }
}

function returnToGrid() {
  library.applyQuery();
}

async function saveSettings(next: WordCloudConfig) {
  config.value = next;
  saveWordCloudConfig(next);
  settingsOpen.value = false;
  await refreshStopTerms();
  await nextTick();
  observeContainer();
  measure();
  renderCloud();
}

watch(
  filteredWords,
  () => {
    if (!loading.value) scheduleRender();
  },
);

onMounted(async () => {
  await nextTick();
  resizeObserver = new ResizeObserver(() => {
    measure();
    scheduleRender();
  });
  observeContainer();
  await loadData();
});

onBeforeUnmount(() => {
  resizeObserver?.disconnect();
  window.clearTimeout(renderTimer ?? undefined);
  window.clearTimeout(noticeTimer ?? undefined);
});
</script>

<template>
  <section class="wordcloud-view">
    <div class="library-head">
      <div class="library-title-group">
        <h1 class="library-title">提示词词云</h1>
        <span class="library-count">{{ summary }}</span>
      </div>
      <div class="wordcloud-actions">
        <button class="button ghost" type="button" @click="returnToGrid">
          返回图片
        </button>
        <button class="button ghost" type="button" :disabled="loading" @click="loadData">
          重新统计
        </button>
        <button
          class="button ghost"
          type="button"
          title="词云显示数量、最小出现次数和常见词选项"
          @click="settingsOpen = true"
        >
          词云选项
        </button>
      </div>
    </div>

    <div v-if="loading" class="grid-empty">
      <p class="muted">正在统计提示词…</p>
    </div>
    <div v-else-if="error" class="library-error">
      <span>{{ error }}</span>
    </div>
    <div v-else-if="filteredWords.length === 0" class="grid-empty">
      <div class="empty-mark" />
      <h2>没有可展示的提示词</h2>
      <p>请检查索引状态，或在词云选项中降低最小出现次数。</p>
    </div>
    <template v-else>
      <div ref="container" class="wordcloud-canvas">
        <svg
          class="wordcloud-svg"
          :viewBox="`0 0 ${width} ${height}`"
          role="img"
          aria-label="提示词词云"
        >
          <g :transform="`translate(${width / 2}, ${height / 2})`">
            <text
              v-for="word in placed"
              :key="word.text"
              class="wordcloud-word"
              :class="{
                included: queryTermState(library.query, word.text) === 'positive',
                excluded: queryTermState(library.query, word.text) === 'negative',
              }"
              :x="word.x"
              :y="word.y"
              :transform="`rotate(${word.rotate ?? 0})`"
              :style="{
                fontSize: `${word.size}px`,
                fontFamily: FONT_FAMILY,
                fill: wordColor(word.text),
              }"
              text-anchor="middle"
              dominant-baseline="middle"
              role="button"
              tabindex="0"
              :aria-label="`搜索词 ${word.text}，${word.count} 张图片`"
              @click="pick($event, word.text)"
              @keydown="onWordKeydown($event, word.text)"
            >
              <title>{{ word.text }} · {{ word.count }} 张图片</title>
              {{ word.text }}
            </text>
          </g>
        </svg>
      </div>

      <div class="wordcloud-top-list">
        <div class="section-title">高频词</div>
        <div class="wordcloud-top-items">
          <button
            v-for="word in topWords"
            :key="word.term"
            class="wordcloud-top-item"
            :class="{
              included: queryTermState(library.query, word.term) === 'positive',
              excluded: queryTermState(library.query, word.term) === 'negative',
            }"
            type="button"
            :title="`点击加入搜索，Ctrl+点击排除：${word.term}`"
            @click="pick($event, word.term)"
          >
            <span>{{ word.term }}</span>
            <small>{{ word.count }}</small>
          </button>
        </div>
      </div>
    </template>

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
