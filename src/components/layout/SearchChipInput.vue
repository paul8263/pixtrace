<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, ref, watch } from "vue";
import { suggestPromptTerms } from "@/api/backend";
import { useLibraryStore } from "@/stores/library";
import {
  chipKey,
  parseSingleTerm,
  parseTerms,
  serializeQuery,
  type SearchChip,
} from "@/utils/searchQuery";

const props = withDefaults(
  defineProps<{
    modelValue: string;
    disabled?: boolean;
  }>(),
  { disabled: false },
);

const library = useLibraryStore();

interface Suggestion {
  insert: string;
  label: string;
  hint?: string;
}

const emit = defineEmits<{
  (event: "update:modelValue", value: string): void;
  (event: "search"): void;
  (event: "clear"): void;
}>();

const tokens = ref<SearchChip[]>([]);
const draft = ref("");
const editingIndex = ref<number | null>(null);
const editingText = ref("");
const composing = ref(false);
const inputRef = ref<HTMLInputElement | null>(null);
const editorRef = ref<HTMLInputElement | null>(null);
const chipsRef = ref<HTMLDivElement | null>(null);

const inputFocused = ref(false);
const showSuggestions = ref(false);
const suggestionIndex = ref(-1);
const promptSuggestions = ref<Suggestion[]>([]);
let promptSuggestionTimer: ReturnType<typeof setTimeout> | null = null;
let promptSuggestionEpoch = 0;
let suppressSuggestion = false;

const hasContent = computed(
  () => tokens.value.length > 0 || draft.value.length > 0,
);
const placeholder = computed(() =>
  tokens.value.length > 0
    ? "继续输入…"
    : "搜索提示词或字段，如 model:sdxl、steps:>=20",
);

const fieldMatch = computed(() =>
  draft.value.match(/^\s*(-?)([a-zA-Z]+):(.*)$/),
);
const isFieldDraft = computed(() => fieldMatch.value !== null);

const fieldSuggestions = computed<Suggestion[]>(() => {
  if (props.disabled) return [];
  const match = fieldMatch.value;
  if (!match) return [];
  const exclude = match[1] === "-" ? "-" : "";
  const field = match[2].toLowerCase();
  const partial = match[3].trim().toLowerCase();

  let values: string[] = [];
  let hint = "";
  switch (field) {
    case "model":
      values = library.filterOptions.models;
      break;
    case "sampler":
      values = library.filterOptions.samplers;
      break;
    case "lora":
      values = library.filterOptions.loras;
      break;
    case "format":
      values = ["png", "jpg", "jpeg", "webp"];
      break;
    case "status":
      values = ["ok", "partial", "no_meta", "error", "pending"];
      hint = "解析状态";
      break;
    case "has":
      values = ["workflow", "lora", "error"];
      break;
    case "steps":
      values = [">=20", "20..30"];
      hint = ">=N 或 N..M";
      break;
    case "cfg":
      values = [">=5", "5..8"];
      hint = ">=N 或 N..M";
      break;
    case "rating":
      values = [">=4", "4..5", "unrated"];
      hint = "1–5 星或 unrated";
      break;
    case "seed":
      values = ["12345", "1000..2000"];
      hint = "精确值或区间";
      break;
    case "date":
      values = ["2026-01-01..2026-06-30"];
      hint = "YYYY-MM-DD..YYYY-MM-DD";
      break;
    case "size":
      values = [">=1024x1024", "512x*"];
      hint = "宽x高，可用 *";
      break;
    default:
      return [];
  }

  return values
    .filter((value) => {
      if (!partial) return true;
      const lower = value.toLowerCase();
      return lower !== partial && lower.includes(partial);
    })
    .slice(0, 8)
    .map((value) => ({
      insert: fieldInsert(exclude, field, value),
      label: value,
      hint,
    }));
});

const suggestions = computed<Suggestion[]>(() => {
  if (props.disabled) return [];
  if (isFieldDraft.value) return fieldSuggestions.value;
  return promptSuggestions.value;
});

function schedulePromptSuggestions() {
  window.clearTimeout(promptSuggestionTimer ?? undefined);
  const epoch = ++promptSuggestionEpoch;
  promptSuggestions.value = [];
  const raw = draft.value.trim();
  if (
    props.disabled ||
    !raw ||
    isQuoteOpen(raw) ||
    isFieldDraft.value
  ) {
    return;
  }
  const exclude = raw.startsWith("-");
  const prefix = exclude ? raw.slice(1).trim() : raw;
  if (!prefix || /\s/.test(prefix)) return;

  promptSuggestionTimer = window.setTimeout(async () => {
    try {
      const words = await suggestPromptTerms(prefix, 8);
      if (epoch !== promptSuggestionEpoch) return;
      promptSuggestions.value = words.map((word) => ({
        insert: exclude ? `-${word.term}` : word.term,
        label: word.term,
        hint: `${word.count} 张`,
      }));
    } catch {
      if (epoch === promptSuggestionEpoch) {
        promptSuggestions.value = [];
      }
    }
  }, 160);
}

function fieldInsert(exclude: string, field: string, value: string): string {
  const token = `${field}:${value}`;
  return /\s/.test(token) ? `${exclude}"${token}"` : `${exclude}${token}`;
}

function applySuggestion(suggestion: Suggestion) {
  suppressSuggestion = true;
  draft.value = suggestion.insert;
  showSuggestions.value = false;
  suggestionIndex.value = -1;
  void nextTick(() => {
    suppressSuggestion = false;
    inputRef.value?.focus();
  });
}

function serialize(): string {
  return serializeQuery(tokens.value, draft.value);
}

function emitQuery() {
  emit("update:modelValue", serialize());
}

function addChip(chip: SearchChip) {
  const key = chipKey(chip);
  if (tokens.value.some((token) => chipKey(token) === key)) return;
  tokens.value = [...tokens.value, chip];
}

function scrollToEnd() {
  void nextTick(() => {
    const element = chipsRef.value;
    if (element) element.scrollLeft = element.scrollWidth;
  });
}

function commitDraft() {
  const text = draft.value.trim();
  if (!text) {
    draft.value = "";
    return;
  }
  for (const chip of parseTerms(text)) addChip(chip);
  draft.value = "";
  emitQuery();
  scrollToEnd();
}

function removeToken(index: number) {
  if (props.disabled) return;
  const next = [...tokens.value];
  next.splice(index, 1);
  tokens.value = next;
  if (editingIndex.value === index) {
    editingIndex.value = null;
    editingText.value = "";
  } else if (
    editingIndex.value !== null &&
    editingIndex.value > index
  ) {
    editingIndex.value -= 1;
  }
  emitQuery();
  if (library.viewMode !== "promptAnalysis") emit("search");
  void nextTick(() => inputRef.value?.focus());
}

function clearAll() {
  if (props.disabled) return;
  tokens.value = [];
  draft.value = "";
  editingIndex.value = null;
  editingText.value = "";
  showSuggestions.value = false;
  emit("update:modelValue", "");
  emit("clear");
  void nextTick(() => inputRef.value?.focus());
}

function onInputFocus() {
  inputFocused.value = true;
  suppressSuggestion = false;
  schedulePromptSuggestions();
  scrollToEnd();
  suggestionIndex.value = suggestions.value.length > 0 ? 0 : -1;
  showSuggestions.value = suggestions.value.length > 0;
}

function onInputBlur() {
  inputFocused.value = false;
  showSuggestions.value = false;
}

function isQuoteOpen(text: string): boolean {
  let open = false;
  for (const char of text) {
    if (char === '"') open = !open;
  }
  return open;
}

function startEditing(index: number) {
  if (props.disabled) return;
  const chip = tokens.value[index];
  if (!chip) return;
  editingIndex.value = index;
  editingText.value = `${chip.exclude ? "-" : ""}${chip.text}`;
  void nextTick(() => {
    const editor = editorRef.value;
    if (!editor) return;
    editor.focus();
    editor.select();
    editor.scrollIntoView({ block: "nearest", inline: "nearest" });
  });
}

function setEditorRef(element: unknown, index: number) {
  if (editingIndex.value === index && element instanceof HTMLInputElement) {
    editorRef.value = element;
  }
}

function commitEditing(search: boolean, refocus = true) {
  const index = editingIndex.value;
  if (index === null) return;
  const chip = parseSingleTerm(editingText.value);
  const next = [...tokens.value];
  if (chip) {
    next[index] = chip;
  } else {
    next.splice(index, 1);
  }
  tokens.value = next;
  editingIndex.value = null;
  editingText.value = "";
  emitQuery();
  if (search && library.viewMode !== "promptAnalysis") emit("search");
  if (refocus) {
    void nextTick(() => inputRef.value?.focus());
  }
  scrollToEnd();
}

function cancelEditing() {
  editingIndex.value = null;
  editingText.value = "";
  void nextTick(() => inputRef.value?.focus());
}

function onEditorBlur() {
  commitEditing(false, false);
}

function onEditorKeydown(event: KeyboardEvent) {
  if (event.isComposing || composing.value) return;
  if (event.key === "Enter") {
    event.preventDefault();
    commitEditing(true, true);
  } else if (event.key === "Escape") {
    event.preventDefault();
    cancelEditing();
  } else if (
    (event.key === "Backspace" || event.key === "Delete") &&
    editingIndex.value !== null
  ) {
    const editor = editorRef.value;
    const fullSelection =
      editor !== null &&
      editingText.value.length > 0 &&
      editor.selectionStart === 0 &&
      editor.selectionEnd === editingText.value.length;
    if (editingText.value === "" || fullSelection) {
      event.preventDefault();
      removeToken(editingIndex.value);
    }
  }
}

function onMainKeydown(event: KeyboardEvent) {
  if (event.isComposing || composing.value) return;
  if (showSuggestions.value && suggestions.value.length > 0) {
    if (event.key === "ArrowDown") {
      event.preventDefault();
      suggestionIndex.value =
        (suggestionIndex.value + 1) % suggestions.value.length;
      return;
    }
    if (event.key === "ArrowUp") {
      event.preventDefault();
      suggestionIndex.value =
        (suggestionIndex.value - 1 + suggestions.value.length) %
        suggestions.value.length;
      return;
    }
    if (event.key === "Tab" || (event.key === "Enter" && isFieldDraft.value)) {
      event.preventDefault();
      applySuggestion(
        suggestions.value[
          Math.max(0, Math.min(suggestionIndex.value, suggestions.value.length - 1))
        ],
      );
      return;
    }
    if (event.key === "Escape") {
      event.preventDefault();
      showSuggestions.value = false;
      return;
    }
  }
  if (event.key === " ") {
    if (isQuoteOpen(draft.value)) return;
    event.preventDefault();
    commitDraft();
    return;
  }
  if (event.key === "Enter") {
    event.preventDefault();
    commitDraft();
    emit("search");
    return;
  }
  if (
    (event.key === "Backspace" || event.key === "Delete") &&
    draft.value === "" &&
    tokens.value.length > 0
  ) {
    event.preventDefault();
    startEditing(tokens.value.length - 1);
    return;
  }
  if (event.key === "Escape") {
    event.preventDefault();
    clearAll();
  }
}

function onPaste(event: ClipboardEvent) {
  const text = event.clipboardData?.getData("text") ?? "";
  if (!text || props.disabled) return;
  event.preventDefault();
  const combined = draft.value + text;
  for (const chip of parseTerms(combined)) addChip(chip);
  draft.value = "";
  showSuggestions.value = false;
  emitQuery();
  scrollToEnd();
}

function focus() {
  if (props.disabled) return;
  if (editingIndex.value !== null) {
    editorRef.value?.focus();
    editorRef.value?.select();
    return;
  }
  inputRef.value?.focus();
  inputRef.value?.select();
}

watch(draft, () => {
  emitQuery();
  schedulePromptSuggestions();
  scrollToEnd();
  suggestionIndex.value = suggestions.value.length > 0 ? 0 : -1;
  showSuggestions.value =
    !suppressSuggestion &&
    inputFocused.value &&
    suggestions.value.length > 0;
});

watch(suggestions, (list) => {
  suggestionIndex.value = list.length > 0 ? 0 : -1;
  showSuggestions.value =
    !suppressSuggestion && inputFocused.value && list.length > 0;
});

watch(
  () => props.modelValue,
  (value) => {
    if (value === serialize()) return;
    tokens.value = parseTerms(value);
    draft.value = "";
    editingIndex.value = null;
    editingText.value = "";
    scrollToEnd();
  },
  { immediate: true },
);

watch(
  () => props.disabled,
  (disabled) => {
    if (disabled) {
      editingIndex.value = null;
      editingText.value = "";
      promptSuggestions.value = [];
      window.clearTimeout(promptSuggestionTimer ?? undefined);
      promptSuggestionEpoch += 1;
    }
  },
);

onBeforeUnmount(() => {
  window.clearTimeout(promptSuggestionTimer ?? undefined);
  promptSuggestionEpoch += 1;
});

defineExpose({ focus });
</script>

<template>
  <div
    class="search-box chip-search"
    :class="{ disabled }"
    role="group"
    aria-label="搜索词"
  >
    <div ref="chipsRef" class="search-chips">
      <template
        v-for="(chip, index) in tokens"
        :key="`${index}-${chipKey(chip)}`"
      >
        <input
          v-if="editingIndex === index"
          :ref="(element) => setEditorRef(element, index)"
          v-model="editingText"
          class="chip-editor"
          type="text"
          :aria-label="`编辑搜索词 ${chip.text}`"
          :style="{
            width: `${Math.max(4, Math.min(28, editingText.length + 2))}ch`,
          }"
          @keydown="onEditorKeydown"
          @blur="onEditorBlur"
          @compositionstart="composing = true"
          @compositionend="composing = false"
        />
        <span
          v-else
          class="search-chip"
          :class="{ exclude: chip.exclude, phrase: chip.phrase }"
          role="button"
          tabindex="0"
          :aria-label="`编辑搜索词 ${chip.text}`"
          :title="chip.phrase ? '短语搜索词，点击编辑' : '点击编辑'"
          @focus="startEditing(index)"
        >
          <span
            v-if="chip.exclude"
            class="search-chip-minus"
            aria-hidden="true"
          >
            −
          </span>
          <span class="search-chip-text">{{ chip.text }}</span>
          <button
            class="search-chip-remove"
            type="button"
            tabindex="-1"
            :aria-label="`删除搜索词 ${chip.text}`"
            @mousedown.prevent
            @click.stop="removeToken(index)"
          >
            ×
          </button>
        </span>
      </template>

      <input
        ref="inputRef"
        v-model="draft"
        class="chip-input"
        type="text"
        :disabled="disabled"
        :placeholder="placeholder"
        aria-label="搜索提示词"
        @keydown="onMainKeydown"
        @paste="onPaste"
        @compositionstart="composing = true"
        @compositionend="composing = false"
        @focus="onInputFocus"
        @blur="onInputBlur"
      />
    </div>

    <div v-if="showSuggestions" class="chip-suggestions">
      <button
        v-for="(suggestion, index) in suggestions"
        :key="suggestion.insert"
        class="chip-suggestion"
        :class="{ active: index === suggestionIndex }"
        type="button"
        @mousedown.prevent="applySuggestion(suggestion)"
        @mouseenter="suggestionIndex = index"
      >
        <span class="chip-suggestion-value">{{ suggestion.label }}</span>
        <span v-if="suggestion.hint" class="chip-suggestion-hint">
          {{ suggestion.hint }}
        </span>
      </button>
    </div>

    <button
      v-if="hasContent"
      class="search-clear"
      type="button"
      title="清除搜索"
      @click="clearAll"
    >
      ×
    </button>
  </div>
</template>
