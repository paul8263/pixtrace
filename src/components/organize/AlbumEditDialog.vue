<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { useOrganizeStore } from "@/stores/organize";

const organize = useOrganizeStore();
const name = ref(organize.albumEditor?.name ?? "");
const busy = ref(false);
const localError = ref<string | null>(null);
const editing = computed(
  () => Boolean(organize.albumEditor && organize.albumEditor.id !== null),
);

async function save() {
  const value = name.value.trim();
  const editor = organize.albumEditor;
  if (!value || !editor || busy.value) return;
  busy.value = true;
  localError.value = null;
  const ok =
    editor.id === null
      ? await organize.createAlbum(value)
      : await organize.updateAlbum(editor.id, value);
  busy.value = false;
  if (ok) organize.closeAlbumEditor();
  else localError.value = organize.error;
}

function close() {
  organize.closeAlbumEditor();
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
      class="settings-panel organize-dialog album-edit-dialog"
      role="dialog"
      aria-modal="true"
      :aria-label="editing ? '修改相册' : '新建相册'"
    >
      <header class="settings-head">
        <h2>{{ editing ? "修改相册" : "新建相册" }}</h2>
        <button class="settings-close" type="button" title="关闭（Esc）" @click="close">
          ×
        </button>
      </header>

      <div class="settings-body organize-dialog-body">
        <label class="filter-field">
          <span class="filter-label">相册名称</span>
          <input
            v-model="name"
            class="filter-input"
            type="text"
            maxlength="80"
            placeholder="例如：角色设计"
            @keydown.enter.prevent="save"
          />
        </label>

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
