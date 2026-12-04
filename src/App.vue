<script setup lang="ts">
import { onBeforeUnmount, onMounted } from "vue";
import AppShell from "@/components/layout/AppShell.vue";
import { installContextMenuGuard } from "@/utils/contextMenuGuard";

let removeContextMenuGuard: (() => void) | null = null;

onMounted(() => {
  removeContextMenuGuard = installContextMenuGuard();
});

onBeforeUnmount(() => {
  removeContextMenuGuard?.();
  removeContextMenuGuard = null;
});
</script>

<template>
  <AppShell />
</template>
