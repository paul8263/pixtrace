<script setup lang="ts">
import { computed, onBeforeUnmount, ref } from "vue";
import { copyText, type ImageDetail } from "@/api/backend";

const props = defineProps<{
  items: ImageDetail[];
  scopeLabel?: string;
}>();

const MIN_HEIGHT = 96;
const sectionRef = ref<HTMLElement | null>(null);
const height = ref<number | null>(null);
const resizing = ref(false);
const expanded = ref<Set<string>>(new Set());
const copied = ref(false);
let startY = 0;
let startHeight = 0;
let copiedTimer: ReturnType<typeof setTimeout> | null = null;

function maxHeight() {
  const available =
    sectionRef.value?.parentElement?.clientHeight ?? window.innerHeight;
  return Math.max(MIN_HEIGHT, available * 0.7);
}

function applyHeight(next: number) {
  height.value = Math.min(Math.max(next, MIN_HEIGHT), maxHeight());
}

function startResize(event: PointerEvent) {
  if (event.button !== 0 || !sectionRef.value) return;
  startY = event.clientY;
  startHeight = sectionRef.value.getBoundingClientRect().height;
  height.value = startHeight;
  resizing.value = true;
  (event.currentTarget as HTMLElement).setPointerCapture(event.pointerId);
  document.body.classList.add("diff-resizing");
  event.preventDefault();
}

function onResize(event: PointerEvent) {
  if (!resizing.value) return;
  applyHeight(startHeight + (startY - event.clientY));
}

function endResize(event: PointerEvent) {
  if (!resizing.value) return;
  resizing.value = false;
  const handle = event.currentTarget as HTMLElement;
  if (handle.hasPointerCapture(event.pointerId)) {
    handle.releasePointerCapture(event.pointerId);
  }
  document.body.classList.remove("diff-resizing");
}

function resetHeight() {
  height.value = null;
  resizing.value = false;
  document.body.classList.remove("diff-resizing");
}

function onResizeKeydown(event: KeyboardEvent) {
  if (event.key === "ArrowUp" || event.key === "ArrowDown") {
    event.preventDefault();
    const current =
      sectionRef.value?.getBoundingClientRect().height ?? MIN_HEIGHT;
    applyHeight(current + (event.key === "ArrowUp" ? 24 : -24));
  } else if (event.key === "Home") {
    event.preventDefault();
    resetHeight();
  }
}

interface Field {
  key: string;
  label: string;
  value: (item: ImageDetail) => string;
}

const fields: Field[] = [
  {
    key: "positive",
    label: "正面提示词",
    value: (item) => item.positivePrompt ?? "",
  },
  {
    key: "negative",
    label: "负面提示词",
    value: (item) => item.negativePrompt ?? "",
  },
  { key: "model", label: "模型", value: (item) => item.modelName ?? "" },
  { key: "sampler", label: "采样器", value: (item) => item.sampler ?? "" },
  {
    key: "steps",
    label: "步数",
    value: (item) => (item.steps === null ? "" : String(item.steps)),
  },
  {
    key: "cfg",
    label: "CFG",
    value: (item) => (item.cfg === null ? "" : String(item.cfg)),
  },
  {
    key: "seed",
    label: "种子",
    value: (item) => (item.seed === null ? "" : String(item.seed)),
  },
  {
    key: "resolution",
    label: "分辨率",
    value: (item) =>
      item.width !== null && item.height !== null
        ? `${item.width}×${item.height}`
        : "",
  },
  { key: "loras", label: "LoRA", value: (item) => item.loras ?? "" },
];

function normalize(field: Field, value: string): string {
  const text = value.trim();
  if (!text) return "";
  switch (field.key) {
    case "positive":
    case "negative":
      return text.replace(/\s*,\s*/g, ", ").replace(/\s+/g, " ").trim();
    case "model":
    case "sampler":
      return text.toLowerCase();
    case "steps":
    case "cfg": {
      const number = Number(text);
      return Number.isFinite(number) ? String(number) : text;
    }
    case "seed":
      return text.replace(/^0+(?=\d)/, "");
    case "loras":
      return text
        .split(/[,\n]/)
        .map((part) => part.trim().toLowerCase())
        .filter(Boolean)
        .sort()
        .join("|");
    default:
      return text;
  }
}

const rows = computed(() =>
  fields.map((field) => {
    const values = props.items.map(field.value);
    const normalized = values.map((value) => normalize(field, value));
    return {
      ...field,
      values,
      different: new Set(normalized).size > 1,
      long:
        (["positive", "negative"].includes(field.key) &&
          values.some((value) => value.trim().length > 0)) ||
        values.some((value) => value.length > 80),
    };
  }),
);

const differentCount = computed(
  () => rows.value.filter((row) => row.different).length,
);
const expandableRows = computed(() => rows.value.filter((row) => row.long));
const allExpanded = computed(
  () =>
    expandableRows.value.length > 0 &&
    expandableRows.value.every((row) => expanded.value.has(row.key)),
);

function toggleRow(key: string) {
  const next = new Set(expanded.value);
  if (next.has(key)) {
    next.delete(key);
  } else {
    next.add(key);
  }
  expanded.value = next;
}

function toggleAllRows() {
  expanded.value = allExpanded.value
    ? new Set()
    : new Set(expandableRows.value.map((row) => row.key));
}

async function copyDifferences() {
  const differing = rows.value.filter((row) => row.different);
  if (differing.length === 0) return;
  const lines = [`参数差异（${differing.length} 项）`];
  for (const row of differing) {
    lines.push("", `[${row.label}]`);
    props.items.forEach((item, index) => {
      lines.push(`${item.relPath}: ${row.values[index] || "—"}`);
    });
  }
  try {
    await copyText(lines.join("\n"));
    copied.value = true;
    window.clearTimeout(copiedTimer ?? undefined);
    copiedTimer = window.setTimeout(() => {
      copied.value = false;
    }, 1600);
  } catch {
    copied.value = false;
  }
}

onBeforeUnmount(() => {
  document.body.classList.remove("diff-resizing");
  window.clearTimeout(copiedTimer ?? undefined);
});
</script>

<template>
  <section
    ref="sectionRef"
    class="diff-table"
    :class="{ resized: height !== null, resizing }"
    :style="height === null ? undefined : { height: `${height}px` }"
  >
    <div
      class="diff-resizer"
      role="separator"
      aria-orientation="horizontal"
      aria-label="调整参数差异栏高度"
      title="拖动调整高度，双击恢复默认"
      tabindex="0"
      @pointerdown="startResize"
      @pointermove="onResize"
      @pointerup="endResize"
      @pointercancel="endResize"
      @dblclick="resetHeight"
      @keydown="onResizeKeydown"
    />
    <header class="diff-head">
      <span class="diff-title">参数差异</span>
      <span class="diff-summary">{{ differentCount }} 项不同</span>
      <span v-if="scopeLabel" class="diff-scope">{{ scopeLabel }}</span>
      <span class="diff-head-spacer" />
      <button
        v-if="expandableRows.length > 0"
        class="button ghost diff-head-button"
        type="button"
        @click="toggleAllRows"
      >
        {{ allExpanded ? "收起全部" : "展开全部" }}
      </button>
      <button
        v-if="differentCount > 0"
        class="button ghost diff-head-button"
        type="button"
        @click="copyDifferences"
      >
        {{ copied ? "已复制" : "复制差异" }}
      </button>
    </header>
    <div class="diff-scroll">
      <table>
        <thead>
          <tr>
            <th class="diff-field">参数</th>
            <th
              v-for="item in items"
              :key="item.id"
              :title="item.relPath"
            >
              {{ item.relPath }}
            </th>
          </tr>
        </thead>
        <tbody>
          <tr
            v-for="row in rows"
            :key="row.key"
            :class="{
              different: row.different,
              expanded: expanded.has(row.key),
            }"
          >
            <th class="diff-field">
              <span>{{ row.label }}</span>
              <button
                v-if="row.long"
                class="diff-expand"
                type="button"
                :aria-expanded="expanded.has(row.key)"
                @click="toggleRow(row.key)"
              >
                {{ expanded.has(row.key) ? "收起" : "展开" }}
              </button>
            </th>
            <td
              v-for="(value, index) in row.values"
              :key="index"
              :title="value"
            >
              <span class="diff-value">{{ value || "—" }}</span>
            </td>
          </tr>
        </tbody>
      </table>
    </div>
  </section>
</template>
