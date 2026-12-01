<script setup lang="ts">
import { computed, reactive, ref, watch } from "vue";
import { getImageAsset, type AssetKind, type ImageDetail } from "@/api/backend";
import { useDuplicatesStore } from "@/stores/duplicates";
import { useLibraryStore } from "@/stores/library";
import { useOrganizeStore } from "@/stores/organize";
import FileInfoPanel from "./FileInfoPanel.vue";
import ParameterPanel from "./ParameterPanel.vue";
import PromptPanel from "./PromptPanel.vue";
import WorkflowJsonViewer from "./WorkflowJsonViewer.vue";

const props = defineProps<{
  detail: ImageDetail | null;
  loading: boolean;
  error: string | null;
}>();

const organize = useOrganizeStore();
const duplicates = useDuplicatesStore();
const library = useLibraryStore();
const albumNames = computed(() => {
  if (!props.detail) return [];
  return props.detail.albumIds
    .map((id) => organize.albums.find((album) => album.id === id)?.name)
    .filter((name): name is string => Boolean(name));
});

function removeTag(tagId: number) {
  if (!props.detail) return;
  void organize.setImageTags([props.detail.id], [], [tagId]);
}

function toggleFavorite() {
  if (!props.detail) return;
  void organize.setFavorite([props.detail.id], !props.detail.favorite);
}

function pickTags() {
  if (props.detail) organize.openTagPicker([props.detail.id]);
}

function pickAlbum() {
  if (props.detail) organize.openAlbumPicker([props.detail.id]);
}

function findSimilar() {
  const detail = props.detail;
  if (!detail) return;
  library.showDuplicates();
  void duplicates.findSimilar(detail.id, detail.relPath);
}

type Tab = "prompt" | "params" | "workflow" | "file";

const tabs: { key: Tab; label: string }[] = [
  { key: "prompt", label: "提示词" },
  { key: "params", label: "参数" },
  { key: "workflow", label: "工作流" },
  { key: "file", label: "文件" },
];

const activeTab = ref<Tab>("prompt");
const assets = reactive<Record<string, string | null>>({});
const assetLoading = reactive<Record<string, boolean>>({});
const showRaw = ref(false);
let assetEpoch = 0;

function keyFor(kind: AssetKind): string {
  return props.detail ? `${props.detail.id}:${kind}` : "";
}

async function ensureAsset(kind: AssetKind): Promise<string | null> {
  if (!props.detail) return null;
  const id = props.detail.id;
  const key = keyFor(kind);
  const requestEpoch = assetEpoch;
  if (key in assets) return assets[key];
  if (assetLoading[key]) return null;
  assetLoading[key] = true;
  try {
    const asset = await getImageAsset(id, kind);
    if (requestEpoch !== assetEpoch) return null;
    assets[key] = asset.text;
    return asset.text;
  } catch {
    if (requestEpoch === assetEpoch) assets[key] = null;
    return null;
  } finally {
    if (requestEpoch === assetEpoch) assetLoading[key] = false;
  }
}

async function loadForTab(tab: Tab) {
  if (!props.detail) return;
  const epoch = assetEpoch;
  if (tab === "workflow") {
    const workflow = await ensureAsset("workflow");
    if (epoch !== assetEpoch) return;
    if (workflow === null) {
      await ensureAsset("prompt");
    }
  }
  if (tab === "prompt" && showRaw.value) {
    await ensureAsset("raw");
  }
}

watch(
  () => props.detail?.id,
  () => {
    assetEpoch += 1;
    for (const key of Object.keys(assets)) delete assets[key];
    for (const key of Object.keys(assetLoading)) delete assetLoading[key];
    void loadForTab(activeTab.value);
  },
  { immediate: true },
);

watch(activeTab, () => {
  void loadForTab(activeTab.value);
});

async function toggleRaw() {
  showRaw.value = !showRaw.value;
  if (showRaw.value) {
    await ensureAsset("raw");
  }
}

const workflowText = computed(() =>
  props.detail
    ? (assets[keyFor("workflow")] ?? assets[keyFor("prompt")] ?? null)
    : null,
);

const workflowLoading = computed(() =>
  props.detail
    ? Boolean(assetLoading[keyFor("workflow")] || assetLoading[keyFor("prompt")])
    : false,
);

const rawText = computed(() =>
  props.detail ? (assets[keyFor("raw")] ?? null) : null,
);

const rawLoading = computed(() =>
  props.detail ? Boolean(assetLoading[keyFor("raw")]) : false,
);
</script>

<template>
  <aside class="metadata-panel">
    <div v-if="loading" class="panel-state">载入元数据…</div>
    <div v-else-if="error" class="panel-state error">{{ error }}</div>
    <template v-else-if="detail">
      <div class="organize-bar">
        <div class="organize-bar-row">
          <button
            class="organize-favorite"
            :class="{ active: detail.favorite }"
            type="button"
            :aria-pressed="detail.favorite"
            @click="toggleFavorite"
          >
            <span aria-hidden="true">{{ detail.favorite ? "★" : "☆" }}</span>
            收藏
          </button>
          <button class="link-button" type="button" @click="pickAlbum">
            加入相册…
          </button>
          <button class="link-button" type="button" @click="findSimilar">
            查找相似…
          </button>
          <span v-for="name in albumNames" :key="name" class="album-chip">
            {{ name }}
          </span>
        </div>
        <div class="organize-tags">
          <span class="filter-label">标签</span>
          <span
            v-for="tag in detail.tags"
            :key="tag.id"
            class="tag-chip"
            :class="`tag-color-${tag.color}`"
          >
            <span class="tag-color-dot" :class="`tag-color-${tag.color}`" />
            {{ tag.name }}
            <button
              class="tag-chip-remove"
              type="button"
              :aria-label="`移除标签 ${tag.name}`"
              @click="removeTag(tag.id)"
            >
              ×
            </button>
          </span>
          <button class="link-button" type="button" @click="pickTags">
            + 标签
          </button>
        </div>
      </div>

      <nav class="panel-tabs">
        <button
          v-for="tab in tabs"
          :key="tab.key"
          class="panel-tab"
          :class="{ active: activeTab === tab.key }"
          @click="activeTab = tab.key"
        >
          {{ tab.label }}
        </button>
      </nav>

      <div class="panel-content">
        <template v-if="activeTab === 'prompt'">
          <PromptPanel
            :positive="detail.positivePrompt"
            :negative="detail.negativePrompt"
            :positive-tokens="detail.positiveTokens"
            :negative-tokens="detail.negativeTokens"
            :positive-tokens-truncated="detail.positiveTokensTruncated"
            :negative-tokens-truncated="detail.negativeTokensTruncated"
          />
          <div v-if="detail.hasRawText" class="raw-block">
            <button class="link-button" @click="toggleRaw">
              {{ showRaw ? "收起原始文本" : "查看原始文本" }}
            </button>
            <p v-if="rawLoading" class="muted">加载中…</p>
            <pre v-else-if="showRaw && rawText" class="json-raw">{{ rawText }}</pre>
            <p v-else-if="showRaw" class="muted">没有原始文本。</p>
          </div>
        </template>

        <ParameterPanel
          v-else-if="activeTab === 'params'"
          :detail="detail"
        />

        <WorkflowJsonViewer
          v-else-if="activeTab === 'workflow'"
          :text="workflowText"
          :loading="workflowLoading"
          empty-text="没有可用的工作流或 prompt JSON。"
        />

        <FileInfoPanel v-else-if="activeTab === 'file'" :detail="detail" />
      </div>
    </template>
    <div v-else class="panel-state">没有选中图像。</div>
  </aside>
</template>
