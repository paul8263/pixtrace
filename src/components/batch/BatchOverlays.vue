<script setup lang="ts">
import { useBatchStore } from "@/stores/batch";
import ModalTransition from "@/components/common/ModalTransition.vue";
import BatchMoveDialog from "./BatchMoveDialog.vue";
import BatchRenameDialog from "./BatchRenameDialog.vue";

const batch = useBatchStore();
</script>

<template>
  <ModalTransition :show="batch.moveDialog !== null">
    <BatchMoveDialog />
  </ModalTransition>
  <ModalTransition :show="batch.renameDialog !== null">
    <BatchRenameDialog />
  </ModalTransition>
</template>
