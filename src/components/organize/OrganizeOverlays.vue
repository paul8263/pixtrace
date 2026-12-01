<script setup lang="ts">
import { useOrganizeStore } from "@/stores/organize";
import ModalTransition from "@/components/common/ModalTransition.vue";
import AlbumEditDialog from "./AlbumEditDialog.vue";
import AlbumPickerDialog from "./AlbumPickerDialog.vue";
import SavedQueryDialog from "./SavedQueryDialog.vue";
import TagManagerDialog from "./TagManagerDialog.vue";
import TagPickerDialog from "./TagPickerDialog.vue";

const organize = useOrganizeStore();
</script>

<template>
  <ModalTransition :show="organize.tagManagerOpen">
    <TagManagerDialog />
  </ModalTransition>
  <ModalTransition :show="organize.tagPickerIds !== null">
    <TagPickerDialog />
  </ModalTransition>
  <ModalTransition :show="organize.albumPickerIds !== null">
    <AlbumPickerDialog />
  </ModalTransition>
  <ModalTransition :show="organize.albumEditor !== null">
    <AlbumEditDialog />
  </ModalTransition>
  <ModalTransition :show="organize.savedQueryOpen">
    <SavedQueryDialog />
  </ModalTransition>
</template>
