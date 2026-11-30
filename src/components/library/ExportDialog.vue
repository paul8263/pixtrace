<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted } from "vue";
import { useExportStore } from "@/stores/export";

const store = useExportStore();
const presets = [75, 50, 25];

const progressPercent = computed(() => {
  const progress = store.progress;
  if (!progress || progress.total === 0) return 0;
  return Math.min(100, Math.round((progress.done / progress.total) * 100));
});

const failedPreview = computed(() =>
  (store.result?.failed ?? []).slice(0, 3),
);

function onKeydown(event: KeyboardEvent) {
  if (event.key === "Escape" && !store.busy) {
    event.preventDefault();
    store.close();
  }
}

onMounted(() => window.addEventListener("keydown", onKeydown));
onBeforeUnmount(() => window.removeEventListener("keydown", onKeydown));
</script>

<template>
  <div class="export-backdrop" @click.self="!store.busy && store.close()">
    <section
      class="export-dialog"
      role="dialog"
      aria-modal="true"
      aria-label="导出图片"
    >
      <header class="export-head">
        <h2>导出图片</h2>
        <p>共 {{ store.count.toLocaleString() }} 张图片</p>
      </header>

      <div class="export-body">
        <template v-if="!store.result">
          <div class="export-field">
            <span class="export-label">导出目录</span>
            <div class="export-dir">
              <span :title="store.outputDir || '尚未选择'">
                {{ store.outputDir || "尚未选择" }}
              </span>
              <button
                class="button ghost"
                type="button"
                :disabled="store.busy"
                @click="store.chooseDirectory()"
              >
                选择…
              </button>
            </div>
          </div>

          <div class="export-field">
            <span class="export-label">分辨率</span>
            <label
              class="export-option"
              :class="{ active: store.scaleMode === 'original' }"
            >
              <input
                v-model="store.scaleMode"
                type="radio"
                value="original"
                :disabled="store.busy"
              />
              <span class="export-option-text">
                <strong>保持原分辨率</strong>
                <small>不改变像素尺寸，只清除元数据并重新编码。</small>
              </span>
            </label>
            <label
              class="export-option"
              :class="{ active: store.scaleMode === 'percent' }"
            >
              <input
                v-model="store.scaleMode"
                type="radio"
                value="percent"
                :disabled="store.busy"
              />
              <span class="export-option-text">
                <strong>按百分比缩小</strong>
                <small>保持宽高比，最小 10%，不会放大。</small>
              </span>
            </label>
            <div
              v-if="store.scaleMode === 'percent'"
              class="export-scale-row"
            >
              <label class="export-scale-input">
                <input
                  v-model.number="store.scalePercent"
                  type="number"
                  min="10"
                  max="100"
                  step="1"
                  :disabled="store.busy"
                />
                <span>%</span>
              </label>
              <button
                v-for="preset in presets"
                :key="preset"
                class="button ghost export-preset"
                type="button"
                :disabled="store.busy"
                @click="store.scalePercent = preset"
              >
                {{ preset }}%
              </button>
            </div>
          </div>

          <p class="export-warning">
            导出会重新编码图片并清除提示词、工作流及其他内嵌元数据；原始图片不会被修改。建议选择工作目录之外的目录。
          </p>

          <div class="export-field">
            <span class="export-label">元数据清单</span>
            <label class="filter-check">
              <input
                v-model="store.includeMetadata"
                type="checkbox"
                :disabled="store.busy"
              />
              <span>同时导出提示词与生成参数清单</span>
            </label>
            <div
              v-if="store.includeMetadata"
              class="export-metadata-formats"
            >
              <label class="filter-check">
                <input
                  v-model="store.metadataFormat"
                  type="radio"
                  value="json"
                  :disabled="store.busy"
                />
                <span>JSON</span>
              </label>
              <label class="filter-check">
                <input
                  v-model="store.metadataFormat"
                  type="radio"
                  value="csv"
                  :disabled="store.busy"
                />
                <span>CSV</span>
              </label>
            </div>
            <p class="muted export-hint">
              清单写入独立文件，不会写回导出的图片。
            </p>
          </div>

          <div v-if="store.busy" class="export-progress">
            <div class="export-progress-head">
              <span>{{ store.progress?.phase ?? "导出中…" }}</span>
              <span>
                {{ store.progress?.done ?? 0 }} /
                {{ store.progress?.total ?? store.count }}
              </span>
            </div>
            <div class="export-progress-track">
              <span :style="{ width: `${progressPercent}%` }" />
            </div>
            <p
              v-if="store.progress?.current"
              class="export-current"
              :title="store.progress.current"
            >
              {{ store.progress.current }}
            </p>
            <p v-if="store.progress?.failed" class="export-error">
              已失败 {{ store.progress.failed }} 张
            </p>
          </div>

          <p v-if="store.error" class="export-error">{{ store.error }}</p>
        </template>

        <template v-else>
          <div class="export-result">
            <p class="export-result-title">
              {{
                store.result.canceled
                  ? `已取消，已导出 ${store.result.exported.toLocaleString()} 张`
                  : `已导出 ${store.result.exported.toLocaleString()} 张`
              }}
            </p>
            <p
              v-if="store.result.failed.length"
              class="export-error"
            >
              失败 {{ store.result.failed.length }} 张：
              <template v-for="(failure, index) in failedPreview" :key="failure.id">
                <span v-if="index">；</span>{{ failure.relPath }}：{{ failure.error }}
              </template>
              <template v-if="store.result.failed.length > failedPreview.length">
                …
              </template>
            </p>
            <p class="export-result-dir" :title="store.result.outputDir">
              {{ store.result.outputDir }}
            </p>
            <p
              v-if="store.result.metadataFile"
              class="export-result-dir"
              :title="store.result.metadataFile"
            >
              元数据清单：{{ store.result.metadataFile }}
            </p>
          </div>
        </template>
      </div>

      <footer class="export-foot">
        <template v-if="!store.result">
          <button
            class="button ghost"
            type="button"
            :disabled="!store.busy && store.canceling"
            @click="store.busy ? store.cancel() : store.close()"
          >
            {{ store.busy ? (store.canceling ? "正在取消…" : "取消导出") : "取消" }}
          </button>
          <button
            class="button primary"
            type="button"
            :disabled="store.busy || !store.outputDir"
            @click="store.start()"
          >
            {{ store.busy ? "导出中…" : "开始导出" }}
          </button>
        </template>
        <button
          v-else
          class="button primary"
          type="button"
          @click="store.close()"
        >
          关闭
        </button>
      </footer>
    </section>
  </div>
</template>
