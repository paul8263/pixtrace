<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { getImageOrganize } from "@/api/backend";
import { useOrganizeStore } from "@/stores/organize";

const organize = useOrganizeStore();
const selected = ref<Set<number>>(new Set());
const initial = ref<Set<number>>(new Set());
const mode = ref<"add" | "remove">("add");
const loading = ref(false);
const busy = ref(false);
const localError = ref<string | null>(null);
const single = computed(() => (organize.tagPickerIds?.length ?? 0) === 1);
const canApply = computed(
  () => !loading.value && !busy.value && (single.value || selected.value.size > 0),
);

async function loadCurrent() {
  const ids = organize.tagPickerIds;
  if (!ids || ids.length !== 1) {
    initial.value = new Set();
    selected.value = new Set();
    return;
  }
  loading.value = true;
  localError.value = null;
  try {
    const image = await getImageOrganize(ids[0]);
    const current = new Set(image.tags.map((tag) => tag.id));
    initial.value = current;
    selected.value = new Set(current);
  } catch (cause) {
    localError.value = String(cause);
  } finally {
    loading.value = false;
  }
}

watch(
  () => organize.tagPickerIds,
  () => {
    mode.value = "add";
    void loadCurrent();
  },
  { immediate: true },
);

function toggle(id: number) {
  const next = new Set(selected.value);
  if (next.has(id)) next.delete(id);
  else next.add(id);
  selected.value = next;
}

async function apply() {
  const ids = organize.tagPickerIds;
  if (!ids || busy.value) return;
  busy.value = true;
  localError.value = null;
  let ok = false;
  if (single.value) {
    const add = [...selected.value].filter((id) => !initial.value.has(id));
    const remove = [...initial.value].filter((id) => !selected.value.has(id));
    ok = await organize.setImageTags(ids, add, remove);
  } else if (mode.value === "add") {
    ok = await organize.setImageTags(ids, [...selected.value], []);
  } else {
    ok = await organize.setImageTags(ids, [], [...selected.value]);
  }
  busy.value = false;
  if (ok) organize.closeTagPicker();
  else localError.value = organize.error;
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

onMounted(() => window.addEventListener("keydown", onKeydown, true));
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
            将操作 {{ organize.tagPickerIds?.length ?? 0 }} 张图片。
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
