<script setup lang="ts">
import { computed } from "vue";
import { formatCount, formatRating } from "@/utils/statsFormat";
import type { PromptTermInsight } from "@/api/backend";
import { useLibraryStore } from "@/stores/library";
import { queryTermStates } from "@/utils/searchQuery";

defineProps<{
  items: PromptTermInsight[];
  loading: boolean;
  error: string | null;
  minCount: number;
  limit: number;
  sort: "count" | "average" | "bayesian";
}>();

const library = useLibraryStore();
const queryStates = computed(() => queryTermStates(library.query));

function termState(term: string) {
  return queryStates.value.get(term.toLowerCase()) ?? null;
}

const emit = defineEmits<{
  (event: "sort-change", value: "count" | "average" | "bayesian"): void;
  (event: "select", term: string, payload: MouseEvent | KeyboardEvent): void;
}>();

function updateSort(event: Event) {
  emit(
    "sort-change",
    (event.target as HTMLSelectElement).value as
      | "count"
      | "average"
      | "bayesian",
  );
}
</script>

<template>
  <section class="stats-card stats-insights-card">
    <header class="stats-card-head">
      <div>
        <h2>评分洞察</h2>
        <p>
          按正面提示词统计 · 至少 {{ minCount }} 张 · 最多 {{ limit }} 个词
        </p>
      </div>
    </header>

    <div class="stats-insights-controls">
      <label class="stats-control">
        <span>排序</span>
        <select :value="sort" class="filter-select" @change="updateSort">
          <option value="bayesian">贝叶斯平均分</option>
          <option value="average">平均分</option>
          <option value="count">出现次数</option>
        </select>
      </label>
    </div>

    <div v-if="loading" class="stats-empty">正在计算提示词洞察…</div>
    <div v-else-if="error" class="library-error">
      <span>{{ error }}</span>
    </div>
    <div v-else-if="items.length === 0" class="stats-empty">
      没有达到当前出现次数阈值的提示词。
    </div>
    <div v-else class="stats-insights-scroll">
      <table class="stats-insights-table">
        <thead>
          <tr>
            <th>提示词</th>
            <th class="stats-number">图片数</th>
            <th class="stats-number">已评级</th>
            <th class="stats-number">平均分</th>
            <th class="stats-number">贝叶斯平均</th>
          </tr>
        </thead>
        <tbody>
          <tr
            v-for="item in items"
            :key="item.term"
            class="stats-insight-row"
            :class="{
              included: termState(item.term) === 'positive',
              excluded: termState(item.term) === 'negative',
            }"
            tabindex="0"
            :title="`点击加入搜索，Ctrl+点击排除：${item.term}`"
            @click="emit('select', item.term, $event)"
            @keydown.enter="emit('select', item.term, $event)"
          >
            <td class="stats-term" :title="item.term">{{ item.term }}</td>
            <td class="stats-number">{{ formatCount(item.count) }}</td>
            <td class="stats-number">{{ formatCount(item.ratedCount) }}</td>
            <td class="stats-number">{{ formatRating(item.averageRating) }}</td>
            <td class="stats-number stats-bayes">
              {{ formatRating(item.bayesianRating) }}
            </td>
          </tr>
        </tbody>
      </table>
    </div>

    <p class="stats-insight-note">
      贝叶斯平均以全局平均分为先验，降低“只出现一两次”的提示词排到前列的概率。
      点击词条会加入搜索 chip，可继续添加多个词；点击“查看图片”执行搜索并返回网格。
    </p>
  </section>
</template>
