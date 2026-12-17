<script setup lang="ts">
import { computed } from "vue";
import { formatBytes, formatCount, formatRating } from "@/utils/statsFormat";
import type { StatsBarItem } from "@/utils/statsFormat";

const props = withDefaults(
  defineProps<{
    title: string;
    description?: string;
    items: StatsBarItem[];
    emptyText: string;
    showBytes?: boolean;
    clickable?: boolean;
    activeKey?: string | null;
    activeFilter?: string | null;
  }>(),
  {
    description: "",
    showBytes: false,
    clickable: false,
    activeKey: null,
    activeFilter: null,
  },
);

const emit = defineEmits<{
  (event: "select", item: StatsBarItem): void;
}>();

const maxCount = computed(() =>
  Math.max(1, ...props.items.map((item) => item.count)),
);
const totalCount = computed(() =>
  props.items.reduce((sum, item) => sum + item.count, 0),
);

function barWidth(count: number): string {
  if (count <= 0) return "0%";
  return `${Math.max(2, (count / maxCount.value) * 100)}%`;
}

function percent(count: number): string {
  if (totalCount.value <= 0) return "0.0%";
  return `${((count / totalCount.value) * 100).toFixed(1)}%`;
}

function select(item: StatsBarItem) {
  if (props.clickable) emit("select", item);
}

function isActive(item: StatsBarItem): boolean {
  if (props.activeKey !== null && item.key === props.activeKey) return true;
  return props.activeFilter !== null && item.filter === props.activeFilter;
}
</script>

<template>
  <section class="stats-card stats-bar-card">
    <header class="stats-card-head">
      <div>
        <h2>{{ title }}</h2>
        <p v-if="description">{{ description }}</p>
      </div>
    </header>

    <div v-if="items.length === 0" class="stats-empty">{{ emptyText }}</div>
    <div v-else class="stats-bar-list">
      <button
        v-for="item in items"
        :key="item.key"
        class="stats-bar-row"
        :class="{ clickable, active: isActive(item) }"
        type="button"
        :title="clickable ? `点击筛选：${item.label}` : item.label"
        :disabled="!clickable"
        @click="select(item)"
      >
        <span class="stats-bar-line">
          <span class="stats-bar-label">{{ item.label }}</span>
          <span class="stats-bar-count">
            {{ formatCount(item.count) }} · {{ percent(item.count) }}
          </span>
        </span>
        <span class="stats-bar-track">
          <span class="stats-bar-fill" :style="{ width: barWidth(item.count) }" />
        </span>
        <span class="stats-bar-meta">
          <span v-if="item.averageRating !== null">
            平均 {{ formatRating(item.averageRating) }} ★
          </span>
          <span v-else>暂无评分</span>
          <span v-if="showBytes">{{ formatBytes(item.bytes) }}</span>
        </span>
      </button>
    </div>
  </section>
</template>
