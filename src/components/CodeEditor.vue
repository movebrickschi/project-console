<script setup lang="ts">
import { Compartment, EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";

import { coreEditorExtensions, languageExtension, wrapExtension } from "../composables/codeEditor";
import type { EditorLanguage } from "../utils/editorLanguage";
import "../styles/code-editor.css";

/**
 * CodeMirror 源码编辑器。内容由父组件单向写入，输入通过 update 抛出。
 * 语言和自动换行用 Compartment 热切换，不必重建文档。
 */
const props = withDefaults(
  defineProps<{
    modelValue: string;
    language: EditorLanguage;
    wrap?: boolean;
    active?: boolean;
  }>(),
  { wrap: true, active: true },
);

const emit = defineEmits<{
  "update:modelValue": [string];
  cursor: [position: { line: number; column: number }];
}>();

const hostEl = ref<HTMLDivElement | null>(null);
const languageConf = new Compartment();
const wrapConf = new Compartment();
let view: EditorView | null = null;

const languageExt = computed(() => languageExtension(props.language));
const wrapExt = computed(() => wrapExtension(props.wrap));

function emitCursor(state: EditorState): void {
  const head = state.selection.main.head;
  const line = state.doc.lineAt(head);
  emit("cursor", { line: line.number, column: head - line.from + 1 });
}

function createView(): void {
  const parent = hostEl.value;
  if (parent === null) {
    return;
  }
  view?.destroy();
  view = new EditorView({
    parent,
    state: EditorState.create({
      doc: props.modelValue,
      extensions: [
        ...coreEditorExtensions(),
        languageConf.of(languageExt.value),
        wrapConf.of(wrapExt.value),
        EditorView.updateListener.of((update) => {
          if (update.docChanged) {
            emit("update:modelValue", update.state.doc.toString());
          }
          if (update.docChanged || update.selectionSet) {
            emitCursor(update.state);
          }
        }),
      ],
    }),
  });
  emitCursor(view.state);
  if (props.active) {
    view.focus();
  }
}

onMounted(() => {
  createView();
});

onBeforeUnmount(() => {
  view?.destroy();
  view = null;
});

watch(
  () => props.modelValue,
  (value) => {
    if (view === null) {
      return;
    }
    if (value === view.state.doc.toString()) {
      return;
    }
    view.dispatch({
      changes: { from: 0, to: view.state.doc.length, insert: value },
    });
  },
);

watch(languageExt, (extension) => {
  view?.dispatch({ effects: languageConf.reconfigure(extension) });
});

watch(wrapExt, (extension) => {
  view?.dispatch({ effects: wrapConf.reconfigure(extension) });
});

watch(
  () => props.active,
  (active) => {
    if (!active || view === null) {
      return;
    }
    view.requestMeasure();
    view.focus();
  },
);

defineExpose({
  focus(): void {
    view?.focus();
  },
});
</script>

<template>
  <div ref="hostEl" class="code-host" />
</template>

<style scoped>
.code-host {
  height: 100%;
  min-height: 0;
  overflow: hidden;
  border-radius: var(--radius-sm);
  background: var(--surface-code);
}

.code-host :deep(.cm-editor) {
  height: 100%;
}
</style>
