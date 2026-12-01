<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import {
  copyImage,
  copyText as copyTextToClipboard,
  getImageAsset,
  getImageDetail,
  imageUrl,
  revealImage,
  type ImageDetail,
} from "@/api/backend";
import RatingStars from "@/components/common/RatingStars.vue";
import { useLibraryStore } from "@/stores/library";
import { useOrganizeStore } from "@/stores/organize";
import { useWorkspaceStore } from "@/stores/workspace";
import { formatA1111 } from "@/utils/a1111";
import { loadWorkspaceState, saveWorkspaceState } from "@/utils/workspaceState";
import Filmstrip from "./Filmstrip.vue";
import MetadataPanel from "./MetadataPanel.vue";
import ZoomPanViewer from "./ZoomPanViewer.vue";

const library = useLibraryStore();
const organize = useOrganizeStore();
const workspace = useWorkspaceStore();

const PANEL_MIN = 260;
const PANEL_MAX = 620;
const PANEL_KEY = "pixtrace.detailPanelWidth";
const FILMSTRIP_MIN = 64;
const FILMSTRIP_MAX = 320;
const FILMSTRIP_DEFAULT = 84;
const FILMSTRIP_KEY = "pixtrace.filmstripHeight";

const detail = ref<ImageDetail | null>(null);
const loading = ref(false);
const error = ref<string | null>(null);
const panelWidth = ref(loadPanelWidth());
const panelResizing = ref(false);
const filmstripHeight = ref(loadFilmstripHeight());
const filmstripResizing = ref(false);
let panelStartX = 0;
let panelStartWidth = 0;
let filmstripStartY = 0;
let filmstripStartHeight = 0;
let detailRequest = 0;
const copyMenu = ref<HTMLDetailsElement | null>(null);
const copyNotice = ref<string | null>(null);
let copyNoticeTimer: number | undefined;

function clampPanelWidth(value: number) {
  const max = Math.min(PANEL_MAX, window.innerWidth * 0.6);
  return Math.round(Math.max(PANEL_MIN, Math.min(value, max)));
}

function clampFilmstripHeight(value: number) {
  const max = Math.min(FILMSTRIP_MAX, window.innerHeight * 0.45);
  return Math.round(
    Math.max(FILMSTRIP_MIN, Math.min(value, Math.max(FILMSTRIP_MIN, max))),
  );
}

function loadFilmstripHeight() {
  try {
    const stored = Number(localStorage.getItem(FILMSTRIP_KEY));
    if (Number.isFinite(stored) && stored > 0) {
      return clampFilmstripHeight(stored);
    }
  } catch {
    // Ignore storage failures and fall back to the default height.
  }
  return FILMSTRIP_DEFAULT;
}

function persistFilmstripHeight() {
  try {
    localStorage.setItem(FILMSTRIP_KEY, String(filmstripHeight.value));
  } catch {
    // Height persistence is optional.
  }
  saveWorkspaceState(workspace.workspace?.root, {
    filmstripHeight: filmstripHeight.value,
  });
}

function loadPanelWidth() {
  try {
    const stored = Number(localStorage.getItem(PANEL_KEY));
    if (Number.isFinite(stored) && stored > 0) {
      return clampPanelWidth(stored);
    }
  } catch {
    // Ignore storage failures and fall back to the default width.
  }
  return 360;
}

function persistPanelWidth() {
  try {
    localStorage.setItem(PANEL_KEY, String(panelWidth.value));
  } catch {
    // Width persistence is optional.
  }
  saveWorkspaceState(workspace.workspace?.root, {
    detailPanelWidth: panelWidth.value,
  });
}

function startPanelResize(event: PointerEvent) {
  if (event.button !== 0) return;
  panelStartX = event.clientX;
  panelStartWidth = panelWidth.value;
  panelResizing.value = true;
  (event.currentTarget as HTMLElement).setPointerCapture(event.pointerId);
  document.body.classList.add("detail-panel-resizing");
  event.preventDefault();
}

function onPanelResize(event: PointerEvent) {
  if (!panelResizing.value) return;
  panelWidth.value = clampPanelWidth(
    panelStartWidth - (event.clientX - panelStartX),
  );
}

function endPanelResize(event: PointerEvent) {
  if (!panelResizing.value) return;
  panelResizing.value = false;
  const handle = event.currentTarget as HTMLElement;
  if (handle.hasPointerCapture(event.pointerId)) {
    handle.releasePointerCapture(event.pointerId);
  }
  document.body.classList.remove("detail-panel-resizing");
  persistPanelWidth();
}

function resetPanelWidth() {
  panelWidth.value = 360;
  panelResizing.value = false;
  document.body.classList.remove("detail-panel-resizing");
  try {
    localStorage.removeItem(PANEL_KEY);
  } catch {
    // Ignore storage failures.
  }
  saveWorkspaceState(workspace.workspace?.root, {
    detailPanelWidth: panelWidth.value,
  });
}

function onPanelResizeKeydown(event: KeyboardEvent) {
  if (event.key === "ArrowLeft" || event.key === "ArrowRight") {
    event.preventDefault();
    event.stopPropagation();
    panelWidth.value = clampPanelWidth(
      panelWidth.value + (event.key === "ArrowLeft" ? 16 : -16),
    );
    persistPanelWidth();
  } else if (event.key === "Home") {
    event.preventDefault();
    event.stopPropagation();
    resetPanelWidth();
  }
}

function onWindowResize() {
  panelWidth.value = clampPanelWidth(panelWidth.value);
  filmstripHeight.value = clampFilmstripHeight(filmstripHeight.value);
}

function startFilmstripResize(event: PointerEvent) {
  if (event.button !== 0) return;
  filmstripStartY = event.clientY;
  filmstripStartHeight = filmstripHeight.value;
  filmstripResizing.value = true;
  (event.currentTarget as HTMLElement).setPointerCapture(event.pointerId);
  document.body.classList.add("filmstrip-resizing");
  event.preventDefault();
}

function onFilmstripResize(event: PointerEvent) {
  if (!filmstripResizing.value) return;
  filmstripHeight.value = clampFilmstripHeight(
    filmstripStartHeight - (event.clientY - filmstripStartY),
  );
}

function endFilmstripResize(event: PointerEvent) {
  if (!filmstripResizing.value) return;
  filmstripResizing.value = false;
  const handle = event.currentTarget as HTMLElement;
  if (handle.hasPointerCapture(event.pointerId)) {
    handle.releasePointerCapture(event.pointerId);
  }
  document.body.classList.remove("filmstrip-resizing");
  persistFilmstripHeight();
}

function resetFilmstripHeight() {
  filmstripHeight.value = FILMSTRIP_DEFAULT;
  filmstripResizing.value = false;
  document.body.classList.remove("filmstrip-resizing");
  try {
    localStorage.removeItem(FILMSTRIP_KEY);
  } catch {
    // Ignore storage failures.
  }
  saveWorkspaceState(workspace.workspace?.root, {
    filmstripHeight: filmstripHeight.value,
  });
}

function onFilmstripResizeKeydown(event: KeyboardEvent) {
  if (event.key === "ArrowUp" || event.key === "ArrowDown") {
    event.preventDefault();
    event.stopPropagation();
    filmstripHeight.value = clampFilmstripHeight(
      filmstripHeight.value + (event.key === "ArrowUp" ? 16 : -16),
    );
    persistFilmstripHeight();
  } else if (event.key === "Home") {
    event.preventDefault();
    event.stopPropagation();
    resetFilmstripHeight();
  }
}

const item = computed(() => library.activeItem);

watch(
  () => workspace.workspace?.root,
  (root) => {
    if (!root) return;
    const state = loadWorkspaceState(root);
    panelWidth.value =
      typeof state.detailPanelWidth === "number"
        ? clampPanelWidth(state.detailPanelWidth)
        : 360;
    filmstripHeight.value =
      typeof state.filmstripHeight === "number"
        ? clampFilmstripHeight(state.filmstripHeight)
        : FILMSTRIP_DEFAULT;
  },
  { immediate: true },
);

const imageSrc = computed(() => {
  if (!item.value || !workspace.appInfo) return "";
  return imageUrl(workspace.appInfo.protocolBase, item.value);
});

const position = computed(() => {
  if (library.activeIndex === null) return "单张图片";
  return `${(library.activeIndex + 1).toLocaleString()} / ${library.total.toLocaleString()}`;
});

const stars = computed(() => item.value?.stars ?? null);

function setStars(value: number | null) {
  if (item.value) {
    void library.setRating(item.value.id, value);
  }
}

function closeCopyMenu() {
  copyMenu.value?.removeAttribute("open");
}

function showCopyNotice(message: string) {
  copyNotice.value = message;
  window.clearTimeout(copyNoticeTimer);
  copyNoticeTimer = window.setTimeout(() => {
    copyNotice.value = null;
  }, 2200);
}

async function copyText(text: string, label: string) {
  try {
    await copyTextToClipboard(text);
    showCopyNotice(`${label}已复制`);
  } catch (cause) {
    showCopyNotice(`复制失败：${String(cause)}`);
  }
  closeCopyMenu();
}

function copyA1111() {
  if (!detail.value) return;
  void copyText(formatA1111(detail.value), "A1111 参数");
}

function copySeed() {
  if (detail.value?.seed === null || detail.value?.seed === undefined) {
    showCopyNotice("没有可复制的种子");
    closeCopyMenu();
    return;
  }
  void copyText(String(detail.value.seed), "种子");
}

function copyLoras() {
  const loras = detail.value?.loras;
  if (!loras) {
    showCopyNotice("没有可复制的 LoRA 信息");
    closeCopyMenu();
    return;
  }
  void copyText(loras, "LoRA 列表");
}

async function copyAsset(kind: "workflow" | "prompt") {
  if (!detail.value) return;
  try {
    const asset = await getImageAsset(detail.value.id, kind);
    if (!asset.text) {
      showCopyNotice(kind === "workflow" ? "没有工作流 JSON" : "没有 API prompt");
      closeCopyMenu();
      return;
    }
    await copyText(asset.text, kind === "workflow" ? "工作流 JSON" : "API prompt");
  } catch (cause) {
    showCopyNotice(`读取失败：${String(cause)}`);
    closeCopyMenu();
  }
}

async function copyCurrentImage() {
  if (!detail.value) return;
  closeCopyMenu();
  showCopyNotice("正在复制图片…");
  try {
    await copyImage(detail.value.id);
    showCopyNotice("图片已复制到剪贴板");
  } catch (cause) {
    showCopyNotice(`复制图片失败：${String(cause)}`);
  }
}

async function revealCurrentImage() {
  if (!detail.value) return;
  closeCopyMenu();
  try {
    await revealImage(detail.value.id);
  } catch (cause) {
    showCopyNotice(`定位失败：${String(cause)}`);
  }
}

function isTyping(event: KeyboardEvent): boolean {
  const target = event.target as HTMLElement | null;
  return (
    target?.tagName === "INPUT" ||
    target?.tagName === "TEXTAREA" ||
    target?.tagName === "SELECT"
  );
}

watch(
  [() => item.value?.id, () => library.revision, () => organize.revision],
  async ([id]) => {
    const request = ++detailRequest;
    if (id === undefined || id === null) {
      detail.value = null;
      loading.value = false;
      return;
    }
    loading.value = true;
    error.value = null;
    try {
      const result = await getImageDetail(id);
      if (request !== detailRequest) return;
      detail.value = result;
    } catch (cause) {
      if (request !== detailRequest) return;
      detail.value = null;
      error.value = String(cause);
    } finally {
      if (request === detailRequest) loading.value = false;
    }
  },
  { immediate: true },
);

function onKeydown(event: KeyboardEvent) {
  if (isTyping(event)) return;
  if (document.querySelector(".settings-backdrop")) return;
  if (event.key === "Escape") {
    event.preventDefault();
    library.close();
  } else if (event.key === "ArrowLeft") {
    event.preventDefault();
    void library.step(-1);
  } else if (event.key === "ArrowRight") {
    event.preventDefault();
    void library.step(1);
  } else if (event.key >= "1" && event.key <= "5") {
    event.preventDefault();
    setStars(Number(event.key));
  }
}

onMounted(() => {
  window.addEventListener("keydown", onKeydown);
  window.addEventListener("resize", onWindowResize);
});

onBeforeUnmount(() => {
  window.removeEventListener("keydown", onKeydown);
  window.removeEventListener("resize", onWindowResize);
  window.clearTimeout(copyNoticeTimer);
  document.body.classList.remove("detail-panel-resizing");
  document.body.classList.remove("filmstrip-resizing");
});
</script>

<template>
  <Teleport to="body">
    <div
      class="detail-overlay"
      :class="{ single: library.activeIndex === null }"
      :style="{ '--filmstrip-height': `${filmstripHeight}px` }"
    >
      <header class="detail-topbar">
        <button class="button ghost" @click="library.close()">← 返回</button>
        <span class="detail-filename" :title="item?.relPath">
          {{ item?.relPath ?? "载入中…" }}
        </span>
        <div class="detail-actions">
          <button
            class="button ghost"
            :disabled="
              library.activeIndex === null || library.activeIndex <= 0
            "
            @click="library.step(-1)"
          >
            上一张
          </button>
          <span class="detail-position">{{ position }}</span>
          <button
            class="button ghost"
            :disabled="
              library.activeIndex === null ||
              library.activeIndex >= library.total - 1
            "
            @click="library.step(1)"
          >
            下一张
          </button>
          <details ref="copyMenu" class="detail-copy">
            <summary class="button ghost">复制…</summary>
            <div class="detail-copy-menu">
              <button
                class="context-menu-item"
                type="button"
                :disabled="!detail"
                @click="copyA1111"
              >
                复制 A1111 参数
              </button>
              <button
                class="context-menu-item"
                type="button"
                :disabled="detail?.seed === null"
                @click="copySeed"
              >
                复制种子
              </button>
              <button
                class="context-menu-item"
                type="button"
                :disabled="!detail?.loras"
                @click="copyLoras"
              >
                复制 LoRA 列表
              </button>
              <button
                class="context-menu-item"
                type="button"
                :disabled="!detail?.hasWorkflowJson"
                @click="copyAsset('workflow')"
              >
                复制工作流 JSON
              </button>
              <button
                class="context-menu-item"
                type="button"
                :disabled="!detail?.hasPromptJson"
                @click="copyAsset('prompt')"
              >
                复制 API prompt
              </button>
              <button
                class="context-menu-item"
                type="button"
                :disabled="!detail"
                @click="copyCurrentImage"
              >
                复制图片
              </button>
              <button
                class="context-menu-item"
                type="button"
                :disabled="!detail"
                @click="revealCurrentImage"
              >
                在资源管理器中显示
              </button>
            </div>
          </details>
          <RatingStars
            :model-value="stars"
            class="detail-stars"
            @update:model-value="setStars"
          />
        </div>
      </header>

      <div v-if="copyNotice" class="detail-toast">{{ copyNotice }}</div>

      <div
        class="detail-body"
        :style="{ '--detail-panel-width': `${panelWidth}px` }"
      >
        <div class="detail-viewer">
          <ZoomPanViewer
            v-if="imageSrc"
            :src="imageSrc"
            :alt="item?.relPath ?? ''"
          />
        </div>
        <MetadataPanel :detail="detail" :loading="loading" :error="error" />
        <div
          class="detail-panel-resizer"
          :class="{ resizing: panelResizing }"
          role="separator"
          aria-orientation="vertical"
          aria-label="调整详情面板宽度"
          title="拖动调整宽度，双击恢复默认"
          tabindex="0"
          @pointerdown="startPanelResize"
          @pointermove="onPanelResize"
          @pointerup="endPanelResize"
          @pointercancel="endPanelResize"
          @dblclick="resetPanelWidth"
          @keydown="onPanelResizeKeydown"
        />
      </div>

      <Filmstrip
        v-if="library.activeIndex !== null"
        :height="filmstripHeight"
      />
      <div
        v-if="library.activeIndex !== null"
        class="filmstrip-resizer"
        :class="{ resizing: filmstripResizing }"
        role="separator"
        aria-orientation="horizontal"
        aria-label="调整缩略图面板高度"
        title="拖动调整高度，双击恢复默认"
        tabindex="0"
        @pointerdown="startFilmstripResize"
        @pointermove="onFilmstripResize"
        @pointerup="endFilmstripResize"
        @pointercancel="endFilmstripResize"
        @dblclick="resetFilmstripHeight"
        @keydown="onFilmstripResizeKeydown"
      />
    </div>
  </Teleport>
</template>
