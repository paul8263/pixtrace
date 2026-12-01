<script setup lang="ts">
import { onBeforeUnmount, onMounted, reactive, ref, watch } from "vue";
import { useOrganizeStore } from "@/stores/organize";
import { DEFAULT_TAG_COLOR, TAG_COLORS } from "@/utils/organize";

const organize = useOrganizeStore();
const newName = ref("");
const newColor = ref(DEFAULT_TAG_COLOR);
const busy = ref(false);
const drafts = reactive<Record<number, { name: string; color: string }>>({});

function syncDrafts() {
  for (const tag of organize.tags) {
    if (!drafts[tag.id]) {
      drafts[tag.id] = { name: tag.name, color: tag.color };
    } else {
      drafts[tag.id].color = tag.color;
    }
  }
  for (const id of Object.keys(drafts)) {
    if (!organize.tags.some((tag) => tag.id === Number(id))) {
      delete drafts[Number(id)];
    }
  }
}

watch(() => organize.tags, syncDrafts, { immediate: true, deep: true });

async function createTag() {
  const name = newName.value.trim();
  if (!name || busy.value) return;
  busy.value = true;
  const ok = await organize.createTag(name, newColor.value);
  busy.value = false;
  if (ok) {
    newName.value = "";
    newColor.value = DEFAULT_TAG_COLOR;
    syncDrafts();
  }
}

async function saveTag(id: number) {
  const draft = drafts[id];
  if (!draft || busy.value) return;
  busy.value = true;
  const ok = await organize.updateTag(id, draft.name, draft.color);
  busy.value = false;
  if (ok) {
    drafts[id].name = draft.name.trim();
  }
}

async function removeTag(id: number, name: string, count: number) {
  if (busy.value) return;
  const detail = count > 0 ? `，同时从 ${count} 张图片移除` : "";
  if (!window.confirm(`删除标签“${name}”${detail}？图片本身不会被删除。`)) {
    return;
  }
  busy.value = true;
  await organize.deleteTag(id);
  busy.value = false;
}

function close() {
  organize.closeTagManager();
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
      class="settings-panel organize-dialog tag-manager"
      role="dialog"
      aria-modal="true"
      aria-label="标签管理"
    >
      <header class="settings-head">
        <h2>标签管理</h2>
        <button class="settings-close" type="button" title="关闭（Esc）" @click="close">
          ×
        </button>
      </header>

      <div class="settings-body organize-dialog-body">
        <div class="tag-create-row">
          <input
            v-model="newName"
            class="filter-input"
            type="text"
            maxlength="40"
            placeholder="新标签名称"
            @keydown.enter.prevent="createTag"
          />
          <select v-model="newColor" class="filter-select tag-color-select">
            <option v-for="color in TAG_COLORS" :key="color.value" :value="color.value">
              {{ color.label }}
            </option>
          </select>
          <button
            class="button primary"
            type="button"
            :disabled="busy || !newName.trim()"
            @click="createTag"
          >
            新建
          </button>
        </div>

        <div v-if="organize.error" class="library-error organize-error">
          {{ organize.error }}
        </div>

        <div v-if="organize.tags.length === 0" class="organize-empty">
          还没有标签。新建标签后可在右键菜单、详情页或多选操作条中使用。
        </div>
        <div v-else class="tag-manage-list">
          <div v-for="tag in organize.tags" :key="tag.id" class="tag-manage-row">
            <span class="tag-color-dot" :class="`tag-color-${tag.color}`" />
            <input
              v-model="drafts[tag.id].name"
              class="filter-input"
              type="text"
              maxlength="40"
            />
            <select v-model="drafts[tag.id].color" class="filter-select tag-color-select">
              <option v-for="color in TAG_COLORS" :key="color.value" :value="color.value">
                {{ color.label }}
              </option>
            </select>
            <span class="tag-usage">{{ tag.count }} 张</span>
            <button
              class="button ghost"
              type="button"
              :disabled="busy || !drafts[tag.id].name.trim()"
              @click="saveTag(tag.id)"
            >
              保存
            </button>
            <button
              class="button danger"
              type="button"
              :disabled="busy"
              @click="removeTag(tag.id, tag.name, tag.count)"
            >
              删除
            </button>
          </div>
        </div>
      </div>

      <footer class="settings-foot">
        <button class="button ghost" type="button" @click="close">关闭</button>
      </footer>
    </section>
  </div>
</template>
