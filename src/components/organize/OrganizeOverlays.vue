<script setup lang="ts">
import { useOrganizeStore } from "@/stores/organize";
import AlbumEditDialog from "./AlbumEditDialog.vue";
import AlbumPickerDialog from "./AlbumPickerDialog.vue";
import SavedQueryDialog from "./SavedQueryDialog.vue";
import TagManagerDialog from "./TagManagerDialog.vue";
import TagPickerDialog from "./TagPickerDialog.vue";

const organize = useOrganizeStore();
</script>

<template>
  <TagManagerDialog v-if="organize.tagManagerOpen" />
  <TagPickerDialog v-if="organize.tagPickerIds" />
  <AlbumPickerDialog v-if="organize.albumPickerIds" />
  <AlbumEditDialog v-if="organize.albumEditor" />
  <SavedQueryDialog v-if="organize.savedQueryOpen" />
</template>
