<script setup lang="ts">
import { computed, onBeforeUnmount, ref } from "vue";
import type { ImageDetail } from "@/api/backend";
import { copyText } from "@/api/backend";
import { useLibraryStore } from "@/stores/library";
import { formatA1111 } from "@/utils/a1111";
import { queryTermStates } from "@/utils/searchQuery";

const props = defineProps<{
  detail: ImageDetail;
}>();

interface ParameterValue {
  display: string;
  term: string;
  title?: string;
}

interface ParameterRow {
  label: string;
  values: ParameterValue[];
}

const library = useLibraryStore();
const queryStates = computed(() => queryTermStates(library.query));
const notice = ref<string | null>(null);
let noticeTimer: number | undefined;

const rows = computed<ParameterRow[]>(() => {
  const detail = props.detail;
  const items: ParameterRow[] = [];
  if (detail.modelName) {
    items.push({
      label: "模型",
      values: [
        {
          display: detail.modelName,
          term: `model:${detail.modelName}`,
        },
      ],
    });
  }
  if (detail.loras) {
    const values = detail.loras
      .split(",")
      .map((part) => part.trim())
      .filter(Boolean)
      .map((part) => {
        const separator = part.lastIndexOf(":");
        const name = separator > 0 ? part.slice(0, separator) : part;
        return {
          display: part,
          term: `lora:${name}`,
          title: `点击搜索 LoRA：${name}`,
        };
      });
    if (values.length > 0) items.push({ label: "LoRA", values });
  }
  if (detail.sampler) {
    items.push({
      label: "采样器",
      values: [
        {
          display: detail.sampler,
          term: `sampler:${detail.sampler}`,
        },
      ],
    });
  }
  if (detail.steps !== null) {
    items.push({
      label: "步数",
      values: [{ display: String(detail.steps), term: `steps:${detail.steps}` }],
    });
  }
  if (detail.cfg !== null) {
    items.push({
      label: "CFG",
      values: [{ display: String(detail.cfg), term: `cfg:${detail.cfg}` }],
    });
  }
  if (detail.seed !== null) {
    items.push({
      label: "种子",
      values: [{ display: String(detail.seed), term: `seed:${detail.seed}` }],
    });
  }
  if (detail.width && detail.height) {
    items.push({
      label: "分辨率",
      values: [
        {
          display: `${detail.width} × ${detail.height}`,
          term: `size:${detail.width}x${detail.height}`,
        },
      ],
    });
  }
  return items;
});

const statusNote = computed(() => {
  switch (props.detail.parseStatus) {
    case "partial":
      return "部分元数据未能确定，已回退到文本节点收集。";
    case "no_meta":
      return "该文件没有可解析的生成参数。";
    case "error":
      return props.detail.parseError ?? "解析失败。";
    default:
      return "";
  }
});

function pick(event: MouseEvent, value: ParameterValue) {
  const selection = window.getSelection();
  if (selection && !selection.isCollapsed && selection.toString().trim()) {
    return;
  }
  event.preventDefault();
  addTerm(value.term, event.ctrlKey || event.metaKey);
}

function onKeydown(event: KeyboardEvent, value: ParameterValue) {
  if (event.key === "Enter" || event.key === " ") {
    event.preventDefault();
    addTerm(value.term, event.ctrlKey || event.metaKey);
  }
}

function addTerm(term: string, exclude: boolean) {
  const action = library.addSearchTerm(term, exclude);
  if (action === "empty") return;
  if (action === "exists") {
    notice.value = exclude ? `已在排除词中：${term}` : `已在搜索中：${term}`;
  } else if (action === "replaced") {
    notice.value = exclude ? `已改为排除：${term}` : `已改为包含：${term}`;
  } else {
    notice.value = exclude ? `已排除：${term}` : `已加入搜索：${term}`;
  }
  window.clearTimeout(noticeTimer);
  noticeTimer = window.setTimeout(() => {
    notice.value = null;
  }, 1800);
}

function state(term: string) {
  return queryStates.value.get(term.toLowerCase()) ?? null;
}

async function copyParameters() {
  try {
    await copyText(formatA1111(props.detail));
    notice.value = "A1111 参数已复制";
  } catch (cause) {
    notice.value = `复制失败：${String(cause)}`;
  }
  window.clearTimeout(noticeTimer);
  noticeTimer = window.setTimeout(() => {
    notice.value = null;
  }, 1800);
}

onBeforeUnmount(() => {
  window.clearTimeout(noticeTimer);
});
</script>

<template>
  <div class="parameter-panel">
    <div class="parameter-toolbar">
      <button class="link-button" type="button" @click="copyParameters">
        复制 A1111 参数
      </button>
    </div>
    <dl v-if="rows.length" class="parameter-table">
      <div v-for="row in rows" :key="row.label" class="parameter-row">
        <dt>{{ row.label }}</dt>
        <dd class="parameter-values">
          <span
            v-for="value in row.values"
            :key="value.term"
            class="parameter-token"
            :class="{
              included: state(value.term) === 'positive',
              excluded: state(value.term) === 'negative',
            }"
            role="button"
            tabindex="0"
            :title="value.title ?? `点击加入搜索，Ctrl+点击排除：${value.term}`"
            :aria-label="`搜索参数 ${value.term}`"
            @click="pick($event, value)"
            @keydown="onKeydown($event, value)"
          >
            {{ value.display }}
          </span>
        </dd>
      </div>
    </dl>
    <p v-else class="muted">未提取到生成参数。</p>
    <p v-if="notice" class="prompt-notice">{{ notice }}</p>
    <p v-if="statusNote" class="parse-note">{{ statusNote }}</p>
  </div>
</template>
