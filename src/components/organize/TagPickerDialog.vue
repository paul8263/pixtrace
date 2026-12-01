<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { getImageOrganize } from "@/api/backend";
import { useBatchStore } from "@/stores/batch";
import { useGroupsStore } from "@/stores/groups";
import { useLibraryStore } from "@/stores/library";
import { useOrganizeStore } from "@/stores/organize";

const organize = useOrganizeStore();
const library = useLibraryStore();
const batch = useBatchStore();
const groups = useGroupsStore();
const target = ref(organize.tagPickerTarget);
const count = organize.tagPickerCount;
const singleId = computed(() =>
  target.value?.mode === "ids" && target.value.ids.length === 1
    ? target.value.ids[0]
    : null,
);
const selected = ref<Set<number>>(new Set());
const initial = ref<Set<number>>(new Set());
const mode = ref<"add" | "remove">("add");
const loading = ref(false);
const busy = ref(false);
const localError = ref<string | null>(null);
const single = computed(() => singleId.value !== null);
const canApply = computed(
  () => !loading.value && !busy.value && (single.value || selected.value.size > 0),
);

async function loadCurrent() {
  const id = singleId.value;
  if (id === null) {
    initial.value = new Set();
    selected.value = new Set();
    return;
  }
  loading.value = true;
  localError.value = null;
  try {
    const image = await getImageOrganize(id);
    const current = new Set(image.tags.map((tag) => tag.id));
    initial.value = current;
    selected.value = new Set(current);
  } catch (cause) {
    localError.value = String(cause);
  } finally {
    loading.value = false;
  }
}


function toggle(id: number) {
  const next = new Set(selected.value);
  if (next.has(id)) next.delete(id);
  else next.add(id);
  selected.value = next;
}

async function apply() {
  if (!target.value || busy.value) return;
  busy.value = true;
  localError.value = null;
  let add: number[] = [];
  let remove: number[] = [];
  if (single.value) {
    add = [...selected.value].filter((id) => !initial.value.has(id));
    remove = [...initial.value].filter((id) => !selected.value.has(id));
  } else if (mode.value === "add") {
    add = [...selected.value];
  } else {
    remove = [...selected.value];
  }
  const result = await batch.setTags(target.value, add, remove);
  busy.value = false;
  if (result) {
    organize.closeTagPicker();
    organize.markChanged();
    await Promise.all([
      organize.refresh(),
      library.refresh(),
      library.loadFilterOptions(),
      groups.refresh(),
    ]);
  } else {
    localError.value = batch.error;
  }
}

function close() {
  organize.closeTagPicker();
}

function onKeydown(event: KeyboardEvent) {
  if (event.key === "Escape") {
    event.preventDefault();
    event.stopImmediatePropagation();
    close();
  }
}

onMounted(() => {
  void loadCurrent();
  window.addEventListener("keydown", onKeydown, true);
});
onBeforeUnmount(() => window.removeEventListener("keydown", onKeydown, true));
</script>

<template>
  <div class="settings-backdrop" @click.self="close">
    <section
      class="settings-panel organize-dialog tag-picker"
      role="dialog"
      aria-modal="true"
      aria-label="选择标签"
    >
      <header class="settings-head">
        <h2>选择标签</h2>
        <button class="settings-close" type="button" title="关闭（Esc）" @click="close">
          ×
        </button>
      </header>

      <div class="settings-body organize-dialog-body">
        <p class="muted organize-dialog-hint">
          <template v-if="single">勾选标签后保存，取消勾选会移除该标签。</template>
          <template v-else>
            将操作 {{ count }} 张图片。
          </template>
        </p>

        <div v-if="!single" class="segmented tag-picker-mode">
          <button
            type="button"
            :class="{ active: mode === 'add' }"
            @click="mode = 'add'"
          >
            添加
          </button>
          <button
            type="button"
            :class="{ active: mode === 'remove' }"
            @click="mode = 'remove'"
          >
            移除
          </button>
        </div>

        <div v-if="loading" class="muted">正在读取当前标签…</div>
        <div v-else-if="organize.tags.length === 0" class="organize-empty">
          还没有标签，请先在“标签管理”中创建。
        </div>
        <div v-else class="tag-picker-list">
          <label v-for="tag in organize.tags" :key="tag.id" class="tag-picker-item">
            <input
              type="checkbox"
              :checked="selected.has(tag.id)"
              @change="toggle(tag.id)"
            />
            <span class="tag-color-dot" :class="`tag-color-${tag.color}`" />
            <span>{{ tag.name }}</span>
            <span class="tag-usage">{{ tag.count }}</span>
          </label>
        </div>

        <div v-if="localError || organize.error" class="library-error organize-error">
          {{ localError ?? organize.error }}
        </div>
      </div>

      <footer class="settings-foot">
        <button class="button ghost" type="button" @click="close">取消</button>
        <button
          class="button primary"
          type="button"
          :disabled="!canApply"
          @click="apply"
        >
          {{ single ? "保存" : mode === "add" ? "添加选中标签" : "移除选中标签" }}
        </button>
      </footer>
    </section>
  </div>
</template>
