<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref } from "vue";
import { useBatchStore } from "@/stores/batch";
import { useGroupsStore } from "@/stores/groups";
import { useLibraryStore } from "@/stores/library";
import { useOrganizeStore } from "@/stores/organize";

const organize = useOrganizeStore();
const library = useLibraryStore();
const batch = useBatchStore();
const groups = useGroupsStore();
const target = ref(organize.albumPickerTarget);
const count = organize.albumPickerCount;
const newName = ref("");
const busy = ref(false);
const localError = ref<string | null>(null);

async function refreshAfterChange() {
  organize.closeAlbumPicker();
  organize.markChanged();
  await Promise.all([
    organize.refresh(),
    library.refresh(),
    library.loadFilterOptions(),
    groups.refresh(),
  ]);
}

async function addTo(albumId: number) {
  if (!target.value || busy.value) return;
  busy.value = true;
  localError.value = null;
  const result = await batch.addToAlbum(target.value, albumId);
  busy.value = false;
  if (result) await refreshAfterChange();
  else localError.value = batch.error;
}

async function removeFrom(albumId: number) {
  if (!target.value || busy.value) return;
  busy.value = true;
  localError.value = null;
  const result = await batch.removeFromAlbum(target.value, albumId);
  busy.value = false;
  if (result) await refreshAfterChange();
  else localError.value = batch.error;
}

async function createAndAdd() {
  const name = newName.value.trim();
  if (!name || !target.value || busy.value) return;
  busy.value = true;
  localError.value = null;
  const created = await organize.createAlbum(name);
  if (!created) {
    busy.value = false;
    localError.value = organize.error;
    return;
  }
  const album = organize.albums.find((item) => item.name === name);
  if (!album) {
    busy.value = false;
    localError.value = "相册已创建，但未能加入图片。";
    return;
  }
  const result = await batch.addToAlbum(target.value, album.id);
  busy.value = false;
  if (result) await refreshAfterChange();
  else localError.value = batch.error;
}

function close() {
  organize.closeAlbumPicker();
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
      class="settings-panel organize-dialog album-picker"
      role="dialog"
      aria-modal="true"
      aria-label="加入相册"
    >
      <header class="settings-head">
        <h2>加入相册</h2>
        <button class="settings-close" type="button" title="关闭（Esc）" @click="close">
          ×
        </button>
      </header>

      <div class="settings-body organize-dialog-body">
        <p class="muted organize-dialog-hint">
          将操作 {{ count }} 张图片。
        </p>

        <div v-if="organize.albums.length === 0" class="organize-empty">
          还没有相册。可以先在下方新建一个。
        </div>
        <div v-else class="album-picker-list">
          <div v-for="album in organize.albums" :key="album.id" class="album-picker-row">
            <span class="album-name">{{ album.name }}</span>
            <span class="tag-usage">{{ album.count }} 张</span>
            <button
              class="button ghost"
              type="button"
              :disabled="busy"
              @click="addTo(album.id)"
            >
              加入
            </button>
            <button
              class="button ghost"
              type="button"
              :disabled="busy"
              @click="removeFrom(album.id)"
            >
              移除
            </button>
          </div>
        </div>

        <div class="tag-create-row album-create-row">
          <input
            v-model="newName"
            class="filter-input"
            type="text"
            maxlength="80"
            placeholder="新相册名称"
            @keydown.enter.prevent="createAndAdd"
          />
          <button
            class="button primary"
            type="button"
            :disabled="busy || !newName.trim()"
            @click="createAndAdd"
          >
            新建并加入
          </button>
        </div>

        <div v-if="localError || organize.error" class="library-error organize-error">
          {{ localError ?? organize.error }}
        </div>
      </div>

      <footer class="settings-foot">
        <button class="button ghost" type="button" @click="close">关闭</button>
      </footer>
    </section>
  </div>
</template>
