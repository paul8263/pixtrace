<script setup lang="ts">
import { useBatchStore } from "@/stores/batch";
import { useGroupsStore } from "@/stores/groups";
import { useLibraryStore } from "@/stores/library";
import { useOrganizeStore } from "@/stores/organize";

const batch = useBatchStore();
const library = useLibraryStore();
const organize = useOrganizeStore();
const groups = useGroupsStore();

async function undo() {
  const result = await batch.undo();
  if (!result) return;
  organize.markChanged();
  await Promise.all([
    library.refresh(),
    library.loadFilterOptions(),
    organize.refresh(),
    groups.refresh(),
  ]);
}
</script>

<template>
  <div v-if="batch.progress?.running" class="batch-progress">
    <span class="batch-progress-phase">{{ batch.progress.phase }}</span>
    <span class="batch-progress-count">
      {{ batch.progress.done.toLocaleString() }}
      <template v-if="batch.progress.total">
        / {{ batch.progress.total.toLocaleString() }}
      </template>
      <template v-if="batch.progress.failed">
        · 失败 {{ batch.progress.failed.toLocaleString() }}
      </template>
    </span>
    <span class="batch-progress-track">
      <span
        class="batch-progress-fill"
        :style="{
          width: `${
            batch.progress.total
              ? Math.min(100, Math.round((batch.progress.done / batch.progress.total) * 100))
              : 0
          }%`,
        }"
      />
    </span>
    <button class="button ghost" type="button" @click="batch.cancel()">
      取消
    </button>
  </div>

  <Transition name="batch-toast">
    <div v-if="batch.toast" class="batch-toast">
      <span>{{ batch.toast.message }}</span>
      <button
        v-if="batch.toast.undoable"
        class="link-button"
        type="button"
        @click="undo"
      >
        撤销
      </button>
      <button
        class="batch-toast-close"
        type="button"
        title="关闭"
        @click="batch.clearToast()"
      >
        ×
      </button>
    </div>
  </Transition>
</template>
