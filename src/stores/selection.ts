import { defineStore } from "pinia";
import { computed, reactive, ref } from "vue";

export const MAX_COMPARE = 4;

export const useSelectionStore = defineStore("selection", () => {
  const total = ref(0);
  const selectAllActive = ref(false);
  const selected = reactive(new Set<number>());
  const excluded = reactive(new Set<number>());

  const count = computed(() =>
    selectAllActive.value
      ? Math.max(0, total.value - excluded.size)
      : selected.size,
  );
  const canCompare = computed(
    () => count.value >= 2 && count.value <= MAX_COMPARE,
  );
  const allSelected = computed(
    () => total.value > 0 && count.value >= total.value,
  );

  function setTotal(value: number) {
    total.value = Math.max(0, Math.floor(value));
    if (total.value === 0) {
      selectAllActive.value = false;
      selected.clear();
      excluded.clear();
    }
  }

  function isSelected(id: number): boolean {
    return selectAllActive.value ? !excluded.has(id) : selected.has(id);
  }

  function toggle(id: number) {
    if (selectAllActive.value) {
      if (excluded.has(id)) {
        excluded.delete(id);
      } else {
        excluded.add(id);
      }
      return;
    }
    if (selected.has(id)) {
      selected.delete(id);
    } else {
      selected.add(id);
    }
  }

  function remove(id: number) {
    if (selectAllActive.value) {
      excluded.delete(id);
      return;
    }
    selected.delete(id);
  }

  function selectAll() {
    if (total.value === 0) return;
    selectAllActive.value = true;
    selected.clear();
    excluded.clear();
  }

  function selectNone() {
    selectAllActive.value = false;
    selected.clear();
    excluded.clear();
  }

  function invert() {
    if (total.value === 0) return;
    if (selectAllActive.value) {
      const next = new Set(excluded);
      selectAllActive.value = false;
      selected.clear();
      for (const id of next) selected.add(id);
      excluded.clear();
      return;
    }
    const next = new Set(selected);
    selectAllActive.value = true;
    selected.clear();
    excluded.clear();
    for (const id of next) excluded.add(id);
  }

  function set(ids: number[]) {
    selectAllActive.value = false;
    selected.clear();
    for (const id of ids) selected.add(id);
    excluded.clear();
  }

  function clear() {
    selectNone();
  }

  return {
    total,
    selectAllActive,
    selectedIds: selected,
    excludedIds: excluded,
    count,
    canCompare,
    allSelected,
    setTotal,
    isSelected,
    toggle,
    remove,
    selectAll,
    selectNone,
    invert,
    set,
    clear,
  };
});
