<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import {
  getImageDetail,
  type ImageDetail,
  type ImageSummary,
} from "@/api/backend";
import {
  createViewport,
  resetViewport,
} from "@/composables/useSyncedViewport";
import ImageContextMenu from "@/components/library/ImageContextMenu.vue";
import {
  useCompareStore,
  type CompareFit,
  type CompareLayout,
  type CompareMode,
} from "@/stores/compare";
import { useLibraryStore } from "@/stores/library";
import { useWorkspaceStore } from "@/stores/workspace";
import ComparePane from "./ComparePane.vue";
import CompareStage from "./CompareStage.vue";
import DiffTable from "./DiffTable.vue";

const compare = useCompareStore();
const library = useLibraryStore();
const workspace = useWorkspaceStore();

const modeOptions: { value: CompareMode; label: string; title: string }[] = [
  { value: "side", label: "并排", title: "按网格并排查看" },
  { value: "overlay", label: "叠加", title: "擦除滑块叠加对比" },
  { value: "blink", label: "闪烁", title: "定时切换两张图片" },
  { value: "diff", label: "差异", title: "显示像素差异图" },
];

const layoutOptions: {
  value: CompareLayout;
  label: string;
  title: string;
}[] = [
  { value: "auto", label: "自动", title: "2 张并排，3–4 张 2×2" },
  { value: "row", label: "横排", title: "全部横向排列" },
  { value: "grid", label: "2×2", title: "固定 2×2 网格" },
  { value: "column", label: "竖排", title: "全部纵向排列" },
];

const details = ref<(ImageDetail | null)[]>([]);
const loading = ref(false);
const error = ref<string | null>(null);
const sync = ref(true);
const resetToken = ref(0);
const diffTableOpen = ref(compare.mode === "side");
const blinkInterval = ref(600);
const reducedMotion =
  typeof window !== "undefined" &&
  window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
const blinkPaused = ref(Boolean(reducedMotion));
const contextMenu = ref<{
  image: ImageSummary;
  x: number;
  y: number;
} | null>(null);
const viewport = createViewport();

const base = computed(() => workspace.appInfo?.protocolBase ?? "");
const selected = computed(() => compare.selected);
const pairImages = computed(() => compare.pairImages);
const panesLayout = computed(() =>
  compare.layout === "grid" && compare.count <= 2
    ? "layout-auto"
    : `layout-${compare.layout}`,
);
const pairAspectMismatch = computed(() => {
  const pair = pairImages.value;
  if (!pair) return false;
  const [a, b] = pair;
  if (!a.width || !a.height || !b.width || !b.height) return false;
  const aAspect = a.width / a.height;
  const bAspect = b.width / b.height;
  return Math.abs(aAspect - bAspect) / Math.max(aAspect, bAspect) > 0.005;
});
const aspectWarning = computed(() => {
  if (!pairAspectMismatch.value) return "";
  if (compare.mode === "diff") return "宽高比不同，差异图已拉伸对齐";
  return compare.fit === "width"
    ? "宽高比不同，B 可能被裁切"
    : "宽高比不同，按中心对齐";
});

const completeDetails = computed<ImageDetail[]>(() => {
  if (details.value.length !== selected.value.length) return [];
  const result: ImageDetail[] = [];
  for (let index = 0; index < details.value.length; index += 1) {
    const detail = details.value[index];
    const image = selected.value[index];
    if (!detail || !image || detail.id !== image.id) return [];
    result.push(detail);
  }
  return result;
});

function detailFor(image: ImageSummary): ImageDetail | null {
  const index = selected.value.findIndex((item) => item.id === image.id);
  const detail = index >= 0 ? (details.value[index] ?? null) : null;
  return detail && detail.id === image.id ? detail : null;
}

const pairDetails = computed<
  [ImageDetail | null, ImageDetail | null] | null
>(() =>
  pairImages.value
    ? [detailFor(pairImages.value[0]), detailFor(pairImages.value[1])]
    : null,
);

const pairCompleteDetails = computed<ImageDetail[]>(() => {
  const pair = pairImages.value;
  if (!pair) return [];
  const a = detailFor(pair[0]);
  const b = detailFor(pair[1]);
  return a && b ? [a, b] : [];
});

const tableDetails = computed(() =>
  compare.mode === "side" ? completeDetails.value : pairCompleteDetails.value,
);

const wipePercent = computed({
  get: () => Math.round(compare.wipe * 100),
  set: (value: number) => compare.setWipe(value / 100),
});

watch(
  () => compare.selected.map((item) => item.id).join(","),
  async () => {
    loading.value = true;
    error.value = null;
    details.value = await Promise.all(
      compare.selected.map((item) =>
        getImageDetail(item.id).catch(() => null),
      ),
    );
    loading.value = false;
  },
  { immediate: true },
);

watch(
  () => compare.mode,
  () => {
    resetViews();
    diffTableOpen.value = compare.mode === "side";
    if (compare.mode === "blink") {
      blinkPaused.value = Boolean(reducedMotion);
    }
  },
);

function resetViews() {
  resetViewport(viewport);
  resetToken.value += 1;
}

function setPairSide(side: 0 | 1, event: Event) {
  const value = Number((event.target as HTMLSelectElement).value);
  compare.setPair(side, value);
}

function swapPair() {
  const pair = compare.pair;
  if (pair) compare.setPair(0, pair[1]);
}

function applyFitMode(next: CompareFit) {
  compare.setFit(next);
  resetViews();
}

function openContextMenu(image: ImageSummary, event: MouseEvent) {
  contextMenu.value = {
    image,
    x: event.clientX,
    y: event.clientY,
  };
}

function openContextImage() {
  const menu = contextMenu.value;
  if (!menu) return;
  contextMenu.value = null;
  compare.close();
  library.openImage(menu.image);
}

function requestDeleteFromMenu() {
  const menu = contextMenu.value;
  if (!menu) return;
  contextMenu.value = null;
  library.requestDelete(menu.image, { fromCompare: true });
}

function isFormTarget(target: EventTarget | null): boolean {
  const element = target as HTMLElement | null;
  if (!element) return false;
  return ["INPUT", "SELECT", "TEXTAREA", "BUTTON"].includes(element.tagName);
}

function onKeydown(event: KeyboardEvent) {
  if (event.key === "Escape") {
    if (contextMenu.value || library.deleteTarget) return;
    event.preventDefault();
    compare.close();
    return;
  }
  if (
    event.code === "Space" &&
    compare.mode === "blink" &&
    !isFormTarget(event.target)
  ) {
    event.preventDefault();
    blinkPaused.value = !blinkPaused.value;
  }
}

onMounted(() => window.addEventListener("keydown", onKeydown));
onBeforeUnmount(() => window.removeEventListener("keydown", onKeydown));
</script>

<template>
  <Teleport to="body">
    <div class="compare-overlay">
      <header class="compare-topbar">
        <span class="compare-title">对比 {{ compare.count }} 张</span>

        <div class="segmented compare-modes" role="group" aria-label="对比模式">
          <button
            v-for="option in modeOptions"
            :key="option.value"
            type="button"
            :class="{ active: compare.mode === option.value }"
            :title="option.title"
            :aria-pressed="compare.mode === option.value"
            @click="compare.setMode(option.value)"
          >
            {{ option.label }}
          </button>
        </div>

        <template v-if="compare.mode === 'side'">
          <div
            class="segmented compare-layouts"
            role="group"
            aria-label="对比布局"
          >
            <button
              v-for="option in layoutOptions"
              :key="option.value"
              type="button"
              :class="{ active: compare.layout === option.value }"
              :title="option.title"
              :aria-pressed="compare.layout === option.value"
              @click="compare.setLayout(option.value)"
            >
              {{ option.label }}
            </button>
          </div>
          <label class="compare-sync">
            <input v-model="sync" type="checkbox" />
            <span>同步缩放</span>
          </label>
        </template>

        <template v-else-if="compare.count > 2 && pairImages">
          <label class="compare-pair-field">
            <span>基准 A</span>
            <select
              class="filter-select compare-pair-select"
              :value="pairImages[0].id"
              :title="pairImages[0].relPath"
              @change="setPairSide(0, $event)"
            >
              <option
                v-for="image in selected"
                :key="image.id"
                :value="image.id"
              >
                {{ image.relPath }}
              </option>
            </select>
          </label>
          <label class="compare-pair-field">
            <span>对比 B</span>
            <select
              class="filter-select compare-pair-select"
              :value="pairImages[1].id"
              :title="pairImages[1].relPath"
              @change="setPairSide(1, $event)"
            >
              <option
                v-for="image in selected"
                :key="image.id"
                :value="image.id"
              >
                {{ image.relPath }}
              </option>
            </select>
          </label>
        </template>

        <span class="compare-spacer" />
        <button class="button ghost" type="button" @click="resetViews">
          重置视图
        </button>
        <button class="button ghost" type="button" @click="compare.close()">
          关闭
        </button>
      </header>

      <div v-if="compare.mode !== 'side'" class="compare-mode-bar">
        <button class="button ghost" type="button" @click="swapPair">
          交换 A/B
        </button>
        <div
          class="segmented compare-fit-modes"
          role="group"
          aria-label="图片适配方式"
        >
          <button
            type="button"
            title="图片宽度铺满舞台，上下拖动查看"
            :class="{ active: compare.fit === 'width' }"
            :aria-pressed="compare.fit === 'width'"
            @click="applyFitMode('width')"
          >
            适应宽度
          </button>
          <button
            type="button"
            title="完整显示整张图片，左右可能留有黑边"
            :class="{ active: compare.fit === 'contain' }"
            :aria-pressed="compare.fit === 'contain'"
            @click="applyFitMode('contain')"
          >
            适应窗口
          </button>
        </div>
        <span v-if="pairAspectMismatch" class="compare-diff-warning">
          {{ aspectWarning }}
        </span>
        <template v-if="compare.mode === 'overlay'">
          <span class="compare-mode-label">擦除位置</span>
          <input
            v-model.number="wipePercent"
            class="compare-wipe-slider"
            type="range"
            min="0"
            max="100"
            step="1"
            aria-label="擦除位置"
          />
          <span class="compare-mode-value">{{ wipePercent }}%</span>
          <span class="compare-hint">
            左侧 A · 右侧 B · 拖动分隔线，双击回到中间
          </span>
        </template>
        <template v-else-if="compare.mode === 'blink'">
          <span class="compare-mode-label">闪烁间隔</span>
          <select
            v-model.number="blinkInterval"
            class="filter-select compare-interval-select"
          >
            <option :value="300">300 ms</option>
            <option :value="600">600 ms</option>
            <option :value="1000">1000 ms</option>
          </select>
          <button
            class="button ghost"
            type="button"
            @click="blinkPaused = !blinkPaused"
          >
            {{ blinkPaused ? "继续" : "暂停" }}
          </button>
          <span class="compare-hint">空格键暂停 / 继续</span>
        </template>
        <template v-else>
          <span class="compare-hint">
            越亮的区域差异越大；差异图按较大图归一化到 2048px 以内。
          </span>
        </template>
        <button
          class="button ghost compare-diff-toggle"
          type="button"
          :aria-pressed="diffTableOpen"
          @click="diffTableOpen = !diffTableOpen"
        >
          {{ diffTableOpen ? "收起参数差异" : "展开参数差异" }}
        </button>
      </div>

      <div v-if="error" class="library-error">
        <span>{{ error }}</span>
      </div>

      <div
        v-if="compare.mode === 'side'"
        class="compare-panes"
        :class="panesLayout"
      >
        <ComparePane
          v-for="(image, index) in selected"
          :key="image.id"
          :image="image"
          :detail="details[index] ?? null"
          :base="base"
          :viewport="viewport"
          :sync="sync"
          :reset-token="resetToken"
          @contextmenu="openContextMenu(image, $event)"
        />
      </div>

      <CompareStage
        v-else-if="pairImages && pairDetails"
        :mode="compare.mode"
        :image-a="pairImages[0]"
        :image-b="pairImages[1]"
        :fit="compare.fit"
        :base="base"
        :viewport="viewport"
        :wipe="compare.wipe"
        :blink-interval="blinkInterval"
        :blink-paused="blinkPaused"
        :reset-token="resetToken"
        @update:wipe="compare.setWipe($event)"
        @contextmenu="openContextMenu"
      />

      <DiffTable
        v-if="diffTableOpen && tableDetails.length"
        :items="tableDetails"
        :scope-label="compare.mode === 'side' ? '' : '基准 A / 对比 B'"
      />

      <div v-if="loading" class="compare-loading">正在加载参数…</div>

      <ImageContextMenu
        v-if="contextMenu"
        :image="contextMenu.image"
        :x="contextMenu.x"
        :y="contextMenu.y"
        @open="openContextImage"
        @delete="requestDeleteFromMenu"
        @close="contextMenu = null"
      />
    </div>
  </Teleport>
</template>
