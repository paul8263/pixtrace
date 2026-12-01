<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref } from "vue";
import type { RenamePreview } from "@/api/backend";
import { useBatchStore } from "@/stores/batch";
import { useGroupsStore } from "@/stores/groups";
import { useLibraryStore } from "@/stores/library";
import { useOrganizeStore } from "@/stores/organize";

const batch = useBatchStore();
const library = useLibraryStore();
const organize = useOrganizeStore();
const groups = useGroupsStore();
const target = batch.renameDialog?.target ?? null;
const count = batch.renameDialog?.count ?? 0;
const template = ref("{name}_{index}");
const preview = ref<RenamePreview | null>(null);
const previewing = ref(false);
const busy = ref(false);
const localError = ref<string | null>(null);

async function refreshPreview() {
  if (!target || previewing.value) return;
  previewing.value = true;
  localError.value = null;
  preview.value = await batch.previewRename(target, template.value);
  if (!preview.value) localError.value = batch.error;
  previewing.value = false;
}

async function rename() {
  if (!target || busy.value) return;
  busy.value = true;
  localError.value = null;
  const result = await batch.rename(target, template.value);
  busy.value = false;
  if (result) {
    batch.closeRename();
    await Promise.all([
      library.refresh(),
      library.loadFilterOptions(),
      organize.refresh(),
      groups.refresh(),
    ]);
  } else {
    localError.value = batch.error;
  }
}

function close() {
  batch.closeRename();
}

function onKeydown(event: KeyboardEvent) {
  if (event.key === "Escape") {
    event.preventDefault();
    event.stopImmediatePropagation();
    close();
  }
}

onMounted(() => {
  void refreshPreview();
  window.addEventListener("keydown", onKeydown, true);
});
onBeforeUnmount(() => window.removeEventListener("keydown", onKeydown, true));
</script>

<template>
  <div class="settings-backdrop" @click.self="close">
    <section
      class="settings-panel organize-dialog batch-rename-dialog"
      role="dialog"
      aria-modal="true"
      aria-label="批量重命名"
    >
      <header class="settings-head">
        <h2>批量重命名</h2>
        <button class="settings-close" type="button" title="关闭（Esc）" @click="close">
          ×
        </button>
      </header>

      <div class="settings-body organize-dialog-body">
        <p class="muted organize-dialog-hint">
          将处理 {{ count.toLocaleString() }} 张图片，扩展名保持不变。
        </p>
        <label class="filter-field">
          <span class="filter-label">文件名模板</span>
          <input
            v-model="template"
            class="filter-input"
            type="text"
            @input="preview = null"
            @keydown.enter.prevent="refreshPreview"
          />
        </label>
        <p class="muted organize-dialog-hint">
          可用：{name} {index} {seed} {model} {sampler} {stars} {width} {height} {date}
        </p>
        <div class="tag-create-row">
          <button class="button ghost" type="button" :disabled="previewing" @click="refreshPreview">
            {{ previewing ? "预览中…" : "刷新预览" }}
          </button>
          <span v-if="preview" class="muted">
            共 {{ preview.total.toLocaleString() }} 张，
            {{ preview.conflicts.toLocaleString() }} 个重名将自动追加序号
          </span>
        </div>
        <div v-if="preview?.items.length" class="batch-rename-preview">
          <div
            v-for="item in preview.items.slice(0, 20)"
            :key="item.id"
            class="batch-rename-row"
          >
            <span :title="item.relPath">{{ item.relPath }}</span>
            <span class="batch-rename-arrow">→</span>
            <span :title="item.newRelPath">{{ item.newRelPath }}</span>
            <span v-if="item.conflict" class="selection-warning">重名</span>
            <span v-if="item.error" class="selection-warning">{{ item.error }}</span>
          </div>
        </div>
        <div v-if="localError || batch.error" class="library-error organize-error">
          {{ localError ?? batch.error }}
        </div>
      </div>

      <footer class="settings-foot">
        <button class="button ghost" type="button" @click="close">取消</button>
        <button
          class="button primary"
          type="button"
          :disabled="busy || previewing || !template.trim()"
          @click="rename"
        >
          {{ busy ? "重命名中…" : "开始重命名" }}
        </button>
      </footer>
    </section>
  </div>
</template>
