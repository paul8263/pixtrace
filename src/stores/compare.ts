import { defineStore } from "pinia";
import { computed, ref } from "vue";
import type { ImageSummary } from "@/api/backend";
import { MAX_COMPARE } from "./selection";

export type CompareMode = "side" | "overlay" | "blink" | "diff";
export type CompareLayout = "auto" | "row" | "grid" | "column";
export type CompareFit = "width" | "contain";

export const useCompareStore = defineStore("compare", () => {
  const selected = ref<ImageSummary[]>([]);
  const isOpen = ref(false);
  const mode = ref<CompareMode>("side");
  const layout = ref<CompareLayout>("auto");
  const fit = ref<CompareFit>("width");
  const pair = ref<[number, number] | null>(null);
  const wipe = ref(0.5);

  const count = computed(() => selected.value.length);
  const canCompare = computed(
    () => count.value >= 2 && count.value <= MAX_COMPARE,
  );
  const pairImages = computed<[ImageSummary, ImageSummary] | null>(() => {
    if (selected.value.length < 2) return null;
    if (pair.value) {
      const a = selected.value.find((item) => item.id === pair.value?.[0]);
      const b = selected.value.find((item) => item.id === pair.value?.[1]);
      if (a && b && a.id !== b.id) return [a, b];
    }
    return [selected.value[0], selected.value[1]];
  });

  function normalizePair() {
    const ids = new Set(selected.value.map((item) => item.id));
    if (
      !pair.value ||
      pair.value[0] === pair.value[1] ||
      !ids.has(pair.value[0]) ||
      !ids.has(pair.value[1])
    ) {
      pair.value =
        selected.value.length >= 2
          ? [selected.value[0].id, selected.value[1].id]
          : null;
    }
  }

  function set(images: ImageSummary[]) {
    selected.value = images.slice(0, MAX_COMPARE);
    normalizePair();
    wipe.value = 0.5;
    if (selected.value.length < 2) {
      isOpen.value = false;
    }
  }

  function open() {
    if (canCompare.value) {
      mode.value = "side";
      wipe.value = 0.5;
      isOpen.value = true;
    }
  }

  function close() {
    isOpen.value = false;
  }

  function clear() {
    selected.value = [];
    pair.value = null;
    wipe.value = 0.5;
    isOpen.value = false;
  }

  function setMode(next: CompareMode) {
    mode.value = next;
    wipe.value = 0.5;
  }

  function setLayout(next: CompareLayout) {
    layout.value = next;
  }

  function setFit(next: CompareFit) {
    fit.value = next;
  }

  function setPair(side: 0 | 1, id: number) {
    if (!pair.value || !selected.value.some((item) => item.id === id)) return;
    const other = pair.value[side === 0 ? 1 : 0];
    if (id === other) {
      pair.value =
        side === 0 ? [other, pair.value[0]] : [pair.value[1], other];
      return;
    }
    pair.value =
      side === 0 ? [id, pair.value[1]] : [pair.value[0], id];
  }

  function setWipe(value: number) {
    wipe.value = Math.min(1, Math.max(0, value));
  }

  return {
    selected,
    isOpen,
    mode,
    layout,
    fit,
    pair,
    wipe,
    count,
    canCompare,
    pairImages,
    set,
    open,
    close,
    clear,
    setMode,
    setLayout,
    setFit,
    setPair,
    setWipe,
  };
});
