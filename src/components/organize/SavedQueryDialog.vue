<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import type { SearchParams } from "@/api/backend";
import SearchChipInput from "@/components/layout/SearchChipInput.vue";
import { useLibraryStore } from "@/stores/library";
import { useOrganizeStore } from "@/stores/organize";

const organize = useOrganizeStore();
const library = useLibraryStore();

const editing = computed(() =>
  organize.savedQueryEditId === null
    ? null
    : (organize.savedQueries.find(
        (query) => query.id === organize.savedQueryEditId,
      ) ?? null),
);
const isEditing = computed(() => editing.value !== null);
const dialogTitle = computed(() => {
  if (!editing.value) return "保存当前搜索";
  return editing.value.kind === "smart_album"
    ? "修改智能相册"
    : "修改保存的搜索";
});

const name = ref(editing.value?.name ?? "");
const pinned = ref(editing.value?.pinned ?? true);
const query = ref(editing.value?.params.query ?? library.query);
const busy = ref(false);
const localError = ref<string | null>(null);

const summary = computed(() => {
  const params: SearchParams =
    editing.value?.params ?? library.currentSearchSnapshot();
  const parts: string[] = [];
  if (params.model) parts.push(`模型：${params.model}`);
  if (params.sampler) parts.push(`采样器：${params.sampler}`);
  if (typeof params.rating === "number") {
    parts.push(`恰好 ${params.rating} 星`);
  } else if (typeof params.minRating === "number") {
    parts.push(`至少 ${params.minRating} 星`);
  }
  if (params.favorite) parts.push("收藏");
  if (params.tagIds?.length) parts.push(`${params.tagIds.length} 个标签`);
  if (typeof params.albumId === "number") parts.push("指定相册");
  if (params.hasWorkflow) parts.push("含工作流");
  return parts.length > 0 ? parts.join(" · ") : "无其他筛选条件";
});

async function save() {
  const value = name.value.trim();
  if (!value || busy.value) return;
  busy.value = true;
  localError.value = null;
  let ok = false;
  if (editing.value) {
    const params: SearchParams = {
      ...editing.value.params,
      query: query.value,
    };
    ok = await organize.updateSavedQuery(
      editing.value.id,
      value,
      params,
      editing.value.pinned,
    );
  } else {
    const params: SearchParams = library.currentSearchSnapshot();
    params.query = query.value;
    const kind = pinned.value ? "smart_album" : "search";
    ok = await organize.createSavedQuery(
      value,
      kind,
      params,
      pinned.value,
    );
  }
  busy.value = false;
  if (ok) organize.closeSavedQuery();
  else localError.value = organize.error;
}

function close() {
  organize.closeSavedQuery();
}

function onKeydown(event: KeyboardEvent) {
  if (event.key === "Escape") {
    event.preventDefault();
    event.stopImmediatePropagation();
    close();
  }
}

onMounted(() => window.addEventListener("keydown", onKeydown, true));
onBeforeUnmount(() => window.removeEventListener("keydown", onKeydown, true));
</script>

<template>
  <div class="settings-backdrop" @click.self="close">
    <section
      class="settings-panel organize-dialog saved-query-dialog"
      role="dialog"
      aria-modal="true"
      :aria-label="dialogTitle"
    >
      <header class="settings-head">
        <h2>{{ dialogTitle }}</h2>
        <button class="settings-close" type="button" title="关闭（Esc）" @click="close">
          ×
        </button>
      </header>

      <div class="settings-body organize-dialog-body">
        <div v-if="isEditing" class="saved-query-kind">
          {{ editing?.kind === "smart_album" ? "智能相册" : "保存的搜索" }}
        </div>

        <label class="filter-field">
          <span class="filter-label">名称</span>
          <input
            v-model="name"
            class="filter-input"
            type="text"
            maxlength="80"
            placeholder="例如：高星 SDXL"
            @keydown.enter.prevent="save"
          />
        </label>

        <div class="filter-field">
          <span class="filter-label">关联提示词</span>
          <div class="saved-query-search">
            <SearchChipInput
              :model-value="query"
              @update:model-value="query = $event"
            />
          </div>
          <p class="muted organize-dialog-hint">
            与顶部搜索栏相同：空格提交词块，普通词块为包含，`-词` 为排除，字段检索也适用。
          </p>
        </div>

        <label v-if="!isEditing" class="filter-check">
          <input v-model="pinned" type="checkbox" />
          <span>固定到侧栏，作为智能相册</span>
        </label>

        <p v-if="isEditing" class="muted organize-dialog-hint">
          修改只更新名称与提示词，原有筛选条件保持不变。
        </p>
        <p class="muted organize-dialog-hint">其他筛选条件：{{ summary }}</p>

        <div v-if="localError || organize.error" class="library-error organize-error">
          {{ localError ?? organize.error }}
        </div>
      </div>

      <footer class="settings-foot">
        <button class="button ghost" type="button" @click="close">取消</button>
        <button
          class="button primary"
          type="button"
          :disabled="busy || !name.trim()"
          @click="save"
        >
          保存
        </button>
      </footer>
    </section>
  </div>
</template>
