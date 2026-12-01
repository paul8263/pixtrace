<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { useLibraryStore } from "@/stores/library";
import { useOrganizeStore } from "@/stores/organize";

const organize = useOrganizeStore();
const library = useLibraryStore();
const name = ref("");
const pinned = ref(true);
const busy = ref(false);
const localError = ref<string | null>(null);

const summary = computed(() => {
  const parts: string[] = [];
  const query = library.query.trim();
  if (query) parts.push(`关键词：${query}`);
  if (library.model) parts.push(`模型：${library.model}`);
  if (library.sampler) parts.push(`采样器：${library.sampler}`);
  if (library.rating !== null) {
    parts.push(`${library.ratingMode === "min" ? "至少" : "恰好"} ${library.rating} 星`);
  }
  if (library.favoriteOnly) parts.push("收藏");
  if (library.tagIds.length) parts.push(`${library.tagIds.length} 个标签`);
  if (library.albumId !== null) {
    const album = organize.albums.find((item) => item.id === library.albumId);
    if (album) parts.push(`相册：${album.name}`);
  }
  if (library.hasWorkflow) parts.push("含工作流");
  return parts.length > 0 ? parts.join(" · ") : "全部图片";
});

async function save() {
  const value = name.value.trim();
  if (!value || busy.value) return;
  busy.value = true;
  localError.value = null;
  const kind = pinned.value ? "smart_album" : "search";
  const ok = await organize.createSavedQuery(
    value,
    kind,
    library.currentSearchSnapshot(),
    pinned.value,
  );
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
      aria-label="保存当前搜索"
    >
      <header class="settings-head">
        <h2>保存当前搜索</h2>
        <button class="settings-close" type="button" title="关闭（Esc）" @click="close">
          ×
        </button>
      </header>

      <div class="settings-body organize-dialog-body">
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

        <label class="filter-check">
          <input v-model="pinned" type="checkbox" />
          <span>固定到侧栏，作为智能相册</span>
        </label>

        <p class="muted organize-dialog-hint">当前条件：{{ summary }}</p>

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
