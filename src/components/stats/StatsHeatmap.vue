<script setup lang="ts">
import { computed } from "vue";
import type { StatsDateBucket } from "@/api/backend";

const props = defineProps<{
  dates: StatsDateBucket[];
  activeDate?: string | null;
}>();

const emit = defineEmits<{
  (event: "select", date: string): void;
}>();

const DAYS = 365;

function dateKey(date: Date): string {
  const year = date.getFullYear();
  const month = `${date.getMonth() + 1}`.padStart(2, "0");
  const day = `${date.getDate()}`.padStart(2, "0");
  return `${year}-${month}-${day}`;
}

const counts = computed(
  () => new Map(props.dates.map((item) => [item.date, item.count])),
);

const cells = computed(() => {
  const today = new Date();
  const start = new Date(today.getFullYear(), today.getMonth(), today.getDate());
  start.setDate(start.getDate() - (DAYS - 1));
  const max = Math.max(
    1,
    ...props.dates
      .filter((item) => item.date >= dateKey(start))
      .map((item) => item.count),
  );
  const result: ({ date: string; count: number; level: number } | null)[] = [];
  for (let index = 0; index < start.getDay(); index += 1) {
    result.push(null);
  }
  for (let index = 0; index < DAYS; index += 1) {
    const date = new Date(start);
    date.setDate(start.getDate() + index);
    const key = dateKey(date);
    const count = counts.value.get(key) ?? 0;
    const level =
      count === 0 ? 0 : Math.min(4, Math.max(1, Math.ceil((count / max) * 4)));
    result.push({ date: key, count, level });
  }
  return result;
});

const totalCount = computed(() =>
  cells.value.reduce((sum, cell) => sum + (cell?.count ?? 0), 0),
);

function select(cell: { date: string; count: number } | null) {
  if (cell && cell.count > 0) emit("select", cell.date);
}
</script>

<template>
  <section class="stats-card stats-heatmap-card">
    <header class="stats-card-head">
      <div>
        <h2>文件修改时间分布</h2>
        <p>最近 12 个月 · 点击有图片的日期筛选</p>
      </div>
      <span class="stats-heatmap-total">{{ totalCount.toLocaleString() }} 张</span>
    </header>

    <div class="stats-heatmap-scroll">
      <div class="stats-heatmap-grid" role="grid" aria-label="文件修改时间热力图">
        <button
          v-for="(cell, index) in cells"
          :key="cell?.date ?? `pad-${index}`"
          class="stats-heatmap-cell"
          :class="[
            cell ? `level-${cell.level}` : 'pad',
            { active: Boolean(cell && activeDate === cell.date) },
          ]"
          type="button"
          :disabled="!cell || cell.count === 0"
          :title="cell ? `${cell.date} · ${cell.count} 张图片` : ''"
          @click="select(cell)"
        />
      </div>
    </div>

    <div class="stats-heatmap-legend">
      <span class="muted">少</span>
      <span class="stats-heatmap-cell level-0" />
      <span class="stats-heatmap-cell level-1" />
      <span class="stats-heatmap-cell level-2" />
      <span class="stats-heatmap-cell level-3" />
      <span class="stats-heatmap-cell level-4" />
      <span class="muted">多</span>
    </div>
  </section>
</template>
