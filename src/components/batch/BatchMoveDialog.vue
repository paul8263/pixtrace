<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref } from "vue";
import { pickDirectory } from "@/api/backend";
import { useBatchStore } from "@/stores/batch";
import { useGroupsStore } from "@/stores/groups";
import { useLibraryStore } from "@/stores/library";
import { useOrganizeStore } from "@/stores/organize";

const batch = useBatchStore();
const library = useLibraryStore();
const organize = useOrganizeStore();
const groups = useGroupsStore();
const target = batch.moveDialog?.target ?? null;
const count = batch.moveDialog?.count ?? 0;
const destination = ref("");
const preserveRelative = ref(true);
const busy = ref(false);
const localError = ref<string | null>(null);

async function chooseDestination() {
  const selected = await pickDirectory();
  if (selected) destination.value = selected;
}

async function move() {
  if (!target || !destination.value.trim() || busy.value) return;
  busy.value = true;
  localError.value = null;
  const result = await batch.move(target, destination.value, preserveRelative.value);
  busy.value = false;
  if (result) {
    batch.closeMove();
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
  batch.closeMove();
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
      class="settings-panel organize-dialog batch-move-dialog"
      role="dialog"
      aria-modal="true"
      aria-label="批量移动到目录"
    >
      <header class="settings-head">
        <h2>移动到目录</h2>
        <button class="settings-close" type="button" title="关闭（Esc）" @click="close">
          ×
        </button>
      </header>

      <div class="settings-body organize-dialog-body">
        <p class="muted organize-dialog-hint">
          将移动 {{ count.toLocaleString() }} 张图片，目标目录必须位于当前工作区内。
        </p>
        <label class="filter-field">
          <span class="filter-label">目标目录</span>
          <div class="tag-create-row">
            <input
              v-model="destination"
              class="filter-input"
              type="text"
              readonly
              placeholder="选择工作区内的目录"
            />
            <button class="button ghost" type="button" @click="chooseDestination">
              选择…
            </button>
          </div>
        </label>
        <label class="filter-check">
          <input v-model="preserveRelative" type="checkbox" />
          <span>保留原有相对子目录结构</span>
        </label>
        <p class="muted organize-dialog-hint">
          重名文件会自动追加序号，不会覆盖已有文件。移动后评级、标签、收藏和相册关系会同步迁移。
        </p>
        <div v-if="localError || batch.error" class="library-error organize-error">
          {{ localError ?? batch.error }}
        </div>
      </div>

      <footer class="settings-foot">
        <button class="button ghost" type="button" @click="close">取消</button>
        <button
          class="button primary"
          type="button"
          :disabled="busy || !destination.trim()"
          @click="move"
        >
          {{ busy ? "移动中…" : "开始移动" }}
        </button>
      </footer>
    </section>
  </div>
</template>
