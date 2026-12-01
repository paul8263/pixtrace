<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref } from "vue";
import type { ImageSummary } from "@/api/backend";

const props = withDefaults(
  defineProps<{
    image: ImageSummary;
    x: number;
    y: number;
    selectedCount?: number;
    showSimilar?: boolean;
  }>(),
  { selectedCount: 1, showSimilar: false },
);

const emit = defineEmits<{
  (event: "open"): void;
  (event: "favorite"): void;
  (event: "similar"): void;
  (event: "tag"): void;
  (event: "album"): void;
  (event: "export"): void;
  (event: "delete"): void;
  (event: "close"): void;
}>();

const firstItem = ref<HTMLButtonElement | null>(null);
const count = computed(() => Math.max(1, props.selectedCount));
const multiple = computed(() => count.value > 1);

const position = computed(() => ({
  left: `${Math.max(8, Math.min(props.x, window.innerWidth - 232))}px`,
  top: `${Math.max(8, Math.min(props.y, window.innerHeight - 340))}px`,
}));

function onKeydown(event: KeyboardEvent) {
  if (event.key === "Escape") {
    event.preventDefault();
    emit("close");
  }
}

onMounted(async () => {
  window.addEventListener("keydown", onKeydown);
  await nextTick();
  firstItem.value?.focus();
});

onBeforeUnmount(() => {
  window.removeEventListener("keydown", onKeydown);
});
</script>

<template>
  <div
    class="context-menu-backdrop"
    @click="emit('close')"
    @contextmenu.prevent="emit('close')"
  >
    <div
      class="context-menu"
      :style="position"
      role="menu"
      @click.stop
      @contextmenu.prevent
    >
      <div class="context-menu-title" :title="image.relPath">
        {{ multiple ? `已选 ${count} 张图片` : image.relPath }}
      </div>
      <button
        ref="firstItem"
        class="context-menu-item"
        type="button"
        role="menuitem"
        @click="emit('open')"
      >
        打开图片
      </button>
      <button
        v-if="showSimilar && !multiple"
        class="context-menu-item"
        type="button"
        role="menuitem"
        @click="emit('similar')"
      >
        查找相似…
      </button>
      <button
        class="context-menu-item"
        type="button"
        role="menuitem"
        @click="emit('favorite')"
      >
        {{ multiple ? `收藏 ${count} 张` : "收藏 / 取消收藏" }}
      </button>
      <button
        class="context-menu-item"
        type="button"
        role="menuitem"
        @click="emit('tag')"
      >
        标签…
      </button>
      <button
        class="context-menu-item"
        type="button"
        role="menuitem"
        @click="emit('album')"
      >
        加入相册…
      </button>
      <button
        class="context-menu-item"
        type="button"
        role="menuitem"
        @click="emit('export')"
      >
        {{ multiple ? `导出 ${count} 张…` : "导出图片…" }}
      </button>
      <button
        class="context-menu-item danger"
        type="button"
        role="menuitem"
        @click="emit('delete')"
      >
        {{ multiple ? `删除 ${count} 张…` : "删除图片…" }}
      </button>
    </div>
  </div>
</template>
