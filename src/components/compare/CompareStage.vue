<script setup lang="ts">
import {
  computed,
  onBeforeUnmount,
  onMounted,
  reactive,
  ref,
  watch,
} from "vue";
import {
  diffUrl,
  getCompareDiff,
  imageUrl,
  type CompareDiffResult,
  type ImageSummary,
} from "@/api/backend";
import {
  panViewport,
  resetViewport,
  zoomViewport,
  type SyncedViewport,
} from "@/composables/useSyncedViewport";

const props = defineProps<{
  mode: "overlay" | "blink" | "diff";
  imageA: ImageSummary;
  imageB: ImageSummary;
  base: string;
  viewport: SyncedViewport;
  wipe: number;
  blinkInterval: number;
  blinkPaused: boolean;
  resetToken: number;
}>();

const emit = defineEmits<{
  (event: "update:wipe", value: number): void;
  (event: "contextmenu", image: ImageSummary, payload: MouseEvent): void;
}>();

const stage = ref<HTMLDivElement | null>(null);
const frameEl = ref<HTMLDivElement | null>(null);
const size = reactive({ width: 0, height: 0 });
const failedA = ref(false);
const failedB = ref(false);
const failedDiff = ref(false);
const showA = ref(true);
const diff = ref<CompareDiffResult | null>(null);
const diffLoading = ref(false);
const diffError = ref<string | null>(null);

const srcA = computed(() => imageUrl(props.base, props.imageA));
const srcB = computed(() => imageUrl(props.base, props.imageB));
const diffSrc = computed(() =>
  diff.value ? diffUrl(props.base, diff.value.key) : "",
);

const frame = computed(() => {
  const stageWidth = size.width;
  const stageHeight = size.height;
  if (stageWidth <= 0 || stageHeight <= 0) {
    return { left: 0, top: 0, width: 0, height: 0 };
  }
  const width = props.imageA.width ?? 0;
  const height = props.imageA.height ?? 0;
  if (width <= 0 || height <= 0) {
    return { left: 0, top: 0, width: stageWidth, height: stageHeight };
  }
  const scale = Math.min(stageWidth / width, stageHeight / height);
  const frameWidth = width * scale;
  const frameHeight = height * scale;
  return {
    left: (stageWidth - frameWidth) / 2,
    top: (stageHeight - frameHeight) / 2,
    width: frameWidth,
    height: frameHeight,
  };
});

const frameStyle = computed(() => ({
  left: `${frame.value.left}px`,
  top: `${frame.value.top}px`,
  width: `${frame.value.width}px`,
  height: `${frame.value.height}px`,
}));

const transform = computed(() => {
  const tx =
    (0.5 - props.viewport.cx) * frame.value.width * props.viewport.scale;
  const ty =
    (0.5 - props.viewport.cy) * frame.value.height * props.viewport.scale;
  return `translate(${tx}px, ${ty}px) scale(${props.viewport.scale})`;
});

const clipStyle = computed(() =>
  props.mode === "overlay"
    ? { clipPath: `inset(0 ${(1 - props.wipe) * 100}% 0 0)` }
    : undefined,
);

let observer: ResizeObserver | null = null;
let dragging = false;
let wiping = false;
let lastX = 0;
let lastY = 0;
let blinkTimer: ReturnType<typeof setInterval> | null = null;
let diffRequest = 0;

function measure() {
  const element = stage.value;
  if (!element) return;
  size.width = element.clientWidth;
  size.height = element.clientHeight;
}

function onWheel(event: WheelEvent) {
  const element = frameEl.value;
  if (!element) return;
  const rect = element.getBoundingClientRect();
  if (rect.width <= 0 || rect.height <= 0) return;
  const px = (event.clientX - rect.left) / rect.width;
  const py = (event.clientY - rect.top) / rect.height;
  const factor = Math.exp(-event.deltaY * 0.0015);
  zoomViewport(
    props.viewport,
    factor,
    px,
    py,
    rect,
    rect.width,
    rect.height,
  );
}

function onPointerDown(event: PointerEvent) {
  if (event.button !== 0 || props.viewport.scale <= 1) return;
  dragging = true;
  lastX = event.clientX;
  lastY = event.clientY;
  try {
    (event.currentTarget as HTMLElement).setPointerCapture(event.pointerId);
  } catch {
    // Synthetic pointer events may not be capturable.
  }
}

function onPointerMove(event: PointerEvent) {
  if (!dragging) return;
  const dx = event.clientX - lastX;
  const dy = event.clientY - lastY;
  lastX = event.clientX;
  lastY = event.clientY;
  panViewport(
    props.viewport,
    dx,
    dy,
    frame.value.width,
    frame.value.height,
  );
}

function onPointerUp(event: PointerEvent) {
  if (!dragging) return;
  dragging = false;
  const element = event.currentTarget as HTMLElement;
  if (element.hasPointerCapture(event.pointerId)) {
    element.releasePointerCapture(event.pointerId);
  }
}

function onDoubleClick() {
  resetViewport(props.viewport);
}

function onContextMenu(event: MouseEvent) {
  let image = props.imageA;
  if (props.mode === "overlay") {
    const element = frameEl.value;
    if (element) {
      const rect = element.getBoundingClientRect();
      const ratio =
        rect.width > 0 ? (event.clientX - rect.left) / rect.width : 0.5;
      image = ratio >= props.wipe ? props.imageB : props.imageA;
    }
  } else if (props.mode === "blink") {
    image = showA.value ? props.imageA : props.imageB;
  }
  emit("contextmenu", image, event);
}

function emitWipe(value: number) {
  emit("update:wipe", Math.min(1, Math.max(0, value)));
}

function updateWipeFromEvent(event: PointerEvent) {
  const element = frameEl.value;
  if (!element) return;
  const rect = element.getBoundingClientRect();
  if (rect.width <= 0) return;
  emitWipe((event.clientX - rect.left) / rect.width);
}

function startWipe(event: PointerEvent) {
  wiping = true;
  (event.currentTarget as HTMLElement).setPointerCapture(event.pointerId);
  updateWipeFromEvent(event);
}

function moveWipe(event: PointerEvent) {
  if (!wiping) return;
  updateWipeFromEvent(event);
}

function endWipe(event: PointerEvent) {
  if (!wiping) return;
  wiping = false;
  const element = event.currentTarget as HTMLElement;
  if (element.hasPointerCapture(event.pointerId)) {
    element.releasePointerCapture(event.pointerId);
  }
}

function onWipeKeydown(event: KeyboardEvent) {
  if (event.key === "ArrowLeft" || event.key === "ArrowRight") {
    event.preventDefault();
    emitWipe(props.wipe + (event.key === "ArrowLeft" ? -0.02 : 0.02));
  } else if (event.key === "Home") {
    event.preventDefault();
    emitWipe(0);
  } else if (event.key === "End") {
    event.preventDefault();
    emitWipe(1);
  }
}

function stopBlink() {
  if (blinkTimer) {
    window.clearInterval(blinkTimer);
    blinkTimer = null;
  }
}

function startBlink() {
  stopBlink();
  if (props.mode !== "blink" || props.blinkPaused) {
    showA.value = true;
    return;
  }
  blinkTimer = window.setInterval(() => {
    showA.value = !showA.value;
  }, Math.max(120, props.blinkInterval));
}

watch(
  () => [props.mode, props.blinkInterval, props.blinkPaused] as const,
  startBlink,
  { immediate: true },
);

watch(
  () => `${props.imageA.id}:${props.imageB.id}`,
  () => {
    resetViewport(props.viewport);
    showA.value = true;
    failedA.value = false;
    failedB.value = false;
    failedDiff.value = false;
  },
);

watch(
  () => props.resetToken,
  () => {
    resetViewport(props.viewport);
    showA.value = true;
  },
);

watch(
  () => [props.mode, props.imageA.id, props.imageB.id] as const,
  async ([mode]) => {
    if (mode !== "diff") {
      diffRequest += 1;
      diffLoading.value = false;
      return;
    }
    const request = ++diffRequest;
    diff.value = null;
    diffLoading.value = true;
    diffError.value = null;
    try {
      const result = await getCompareDiff(props.imageA.id, props.imageB.id);
      if (request === diffRequest) {
        diff.value = result;
      }
    } catch (cause) {
      if (request === diffRequest) {
        diff.value = null;
        diffError.value = String(cause);
      }
    } finally {
      if (request === diffRequest) {
        diffLoading.value = false;
      }
    }
  },
  { immediate: true },
);

watch(diffSrc, () => {
  failedDiff.value = false;
});

onMounted(() => {
  measure();
  const element = stage.value;
  if (!element) return;
  observer = new ResizeObserver((entries) => {
    const rect = entries[0]?.contentRect;
    if (!rect) return;
    size.width = rect.width;
    size.height = rect.height;
  });
  observer.observe(element);
});

onBeforeUnmount(() => {
  observer?.disconnect();
  observer = null;
  stopBlink();
  diffRequest += 1;
});
</script>

<template>
  <div ref="stage" class="compare-stage">
    <div
      ref="frameEl"
      class="compare-stage-frame"
      :style="frameStyle"
      @wheel.prevent="onWheel"
      @pointerdown="onPointerDown"
      @pointermove="onPointerMove"
      @pointerup="onPointerUp"
      @pointercancel="onPointerUp"
      @dblclick="onDoubleClick"
      @contextmenu.prevent="onContextMenu"
    >
      <template v-if="mode !== 'diff'">
      <div class="compare-stage-layer">
        <div class="compare-stage-world" :style="{ transform }">
          <img
            v-if="!failedB"
            class="compare-stage-image"
            :src="srcB"
            :alt="imageB.relPath"
            draggable="false"
            @error="failedB = true"
          />
          <span v-else class="compare-pane-fallback">无法预览</span>
        </div>
      </div>
      <div
        class="compare-stage-layer"
        :class="{ hidden: mode === 'blink' && !showA }"
        :style="clipStyle"
      >
        <div class="compare-stage-world" :style="{ transform }">
          <img
            v-if="!failedA"
            class="compare-stage-image"
            :src="srcA"
            :alt="imageA.relPath"
            draggable="false"
            @error="failedA = true"
          />
          <span v-else class="compare-pane-fallback">无法预览</span>
        </div>
      </div>
    </template>

    <div v-else class="compare-stage-layer">
      <div class="compare-stage-world" :style="{ transform }">
        <img
          v-if="diffSrc && !failedDiff"
          class="compare-stage-image"
          :src="diffSrc"
          alt="差异图"
          draggable="false"
          @error="failedDiff = true"
        />
        <span
          v-else-if="failedDiff"
          class="compare-pane-fallback"
        >
          差异图加载失败
        </span>
        <span
          v-else-if="!diffLoading && !diffError"
          class="compare-pane-fallback"
        >
          暂无差异图
        </span>
      </div>
    </div>

    <div
      v-if="mode === 'overlay'"
      class="compare-wipe-divider"
      :style="{ left: `${wipe * 100}%` }"
      role="slider"
      aria-label="擦除对比位置"
      aria-valuemin="0"
      aria-valuemax="100"
      :aria-valuenow="Math.round(wipe * 100)"
      tabindex="0"
      title="拖动调整擦除位置，双击回到中间"
      @pointerdown.stop.prevent="startWipe"
      @pointermove="moveWipe"
      @pointerup="endWipe"
      @pointercancel="endWipe"
      @dblclick.stop="emitWipe(0.5)"
      @keydown="onWipeKeydown"
    >
      <span class="compare-wipe-handle" />
    </div>

    <template v-if="mode === 'overlay'">
      <span class="compare-stage-label left" :title="imageA.relPath">
        A · {{ imageA.relPath }}
      </span>
      <span class="compare-stage-label right" :title="imageB.relPath">
        B · {{ imageB.relPath }}
      </span>
    </template>
    <span
      v-else-if="mode === 'blink'"
      class="compare-stage-label left"
      :title="(showA ? imageA : imageB).relPath"
    >
      {{ showA ? "A" : "B" }} · {{ (showA ? imageA : imageB).relPath }}
    </span>
    <span v-else class="compare-stage-label left">差异图</span>

    <div v-if="mode === 'diff'" class="compare-diff-status">
      <span v-if="diffLoading">正在计算差异…</span>
      <span v-else-if="diffError" class="compare-diff-error">
        {{ diffError }}
      </span>
      <template v-else-if="diff">
        <span v-if="diff.identical">两张图片像素完全一致</span>
        <span v-else>
          差异像素 {{ (diff.diffRatio * 100).toFixed(2) }}% ·
          {{ diff.width }}×{{ diff.height }}
        </span>
        <span v-if="diff.aspectMismatch" class="compare-diff-warning">
          宽高比不同，已拉伸对齐
        </span>
        <span v-if="diff.cached" class="muted">缓存</span>
      </template>
    </div>
    </div>
  </div>
</template>
