<script setup lang="ts">
import { computed, onBeforeUnmount, ref } from "vue";
import {
  copyText,
  searchImages,
  type PromptGroup,
} from "@/api/backend";
import { useCompareStore } from "@/stores/compare";
import { pickRecommendedCompare } from "@/utils/compareRecommend";

const props = defineProps<{
  group: PromptGroup;
}>();

const emit = defineEmits<{
  (event: "back"): void;
}>();

const compare = useCompareStore();
const expanded = ref(false);
const copied = ref(false);
const comparing = ref(false);
let copiedTimer: ReturnType<typeof setTimeout> | null = null;

const sample = computed(() => props.group.sample.trim());

async function copyPrompt() {
  if (!sample.value) return;
  try {
    await copyText(sample.value);
    copied.value = true;
    window.clearTimeout(copiedTimer ?? undefined);
    copiedTimer = window.setTimeout(() => {
      copied.value = false;
    }, 1600);
  } catch {
    copied.value = false;
  }
}

async function compareFirst() {
  if (comparing.value) return;
  comparing.value = true;
  try {
    const page = await searchImages({
      promptHash: props.group.promptHash,
      sort: "rating",
      limit: 500,
    });
    const picks = pickRecommendedCompare(page.items);
    if (picks.length >= 2) {
      compare.setMode("side");
      compare.set(picks);
      compare.open();
    }
  } finally {
    comparing.value = false;
  }
}

onBeforeUnmount(() => {
  window.clearTimeout(copiedTimer ?? undefined);
});
</script>

<template>
  <section class="prompt-group-context">
    <div class="prompt-group-context-head">
      <div class="prompt-group-context-meta">
        <strong>本组提示词</strong>
        <span class="muted">
          {{ group.count.toLocaleString() }} 张 ·
          {{ group.seedCount.toLocaleString() }} 个 seed
        </span>
      </div>
      <div class="prompt-group-context-actions">
        <button
          v-if="sample"
          class="link-button"
          type="button"
          @click="expanded = !expanded"
        >
          {{ expanded ? "收起" : "展开全文" }}
        </button>
        <button
          class="button ghost"
          type="button"
          :disabled="!sample"
          @click="copyPrompt"
        >
          {{ copied ? "已复制" : "复制提示词" }}
        </button>
        <button
          class="button ghost"
          type="button"
          title="按评分、分辨率与 seed 多样性选择最多 4 张"
          :disabled="comparing || group.count < 2"
          @click="compareFirst"
        >
          {{ comparing ? "载入中…" : "推荐对比" }}
        </button>
        <button class="button ghost" type="button" @click="emit('back')">
          返回分组
        </button>
      </div>
    </div>
    <p
      v-if="sample"
      class="prompt-group-context-text"
      :class="{ expanded }"
      :title="sample"
    >
      {{ sample }}
    </p>
    <p v-else class="muted prompt-group-context-empty">
      该组没有可展示的正面提示词。
    </p>
  </section>
</template>
