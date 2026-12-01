<script setup lang="ts">
defineProps<{
  show: boolean;
}>();
</script>

<template>
  <Teleport to="body">
    <Transition name="modal" appear :duration="180">
      <div v-if="show" class="modal-transition-layer">
        <slot />
      </div>
    </Transition>
  </Teleport>
</template>
