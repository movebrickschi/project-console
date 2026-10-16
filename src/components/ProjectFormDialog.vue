<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { hasOpenPopup, useDialogFocus } from "../composables/dialogFocus";

import { pickDirectory } from "../api/dialog";
import { toDaemonError, type DaemonError } from "../api/errors";
import type { Project } from "../api/generated";
import { useProjectsStore } from "../stores/projects";
import TagsInput from "./TagsInput.vue";

const MAX_NAME_CHARS = 100;
const MAX_DESCRIPTION_CHARS = 2_000;
const MAX_TAGS = 20;
const MAX_TAG_CHARS = 50;

const props = defineProps<{ open: boolean; project: Project | null }>();
const emit = defineEmits<{ close: []; saved: [Project] }>();

const projects = useProjectsStore();

const name = ref("");
const rootPath = ref("");
const description = ref("");
const tags = ref<string[]>([]);
const submitting = ref(false);
const failure = ref<DaemonError | null>(null);
const touched = ref(false);

const isEdit = computed(() => props.project !== null);
const title = computed(() => (isEdit.value ? "编辑项目" : "新增项目"));

/** Client-side rules mirror the daemon limits so users get instant feedback. */
const localErrors = computed(() => {
  const errors: Record<string, string> = {};
  if (name.value.trim() === "") {
    errors["name"] = "请填写项目名称";
  } else if (name.value.trim().length > MAX_NAME_CHARS) {
    errors["name"] = `名称最多 ${MAX_NAME_CHARS} 个字符`;
  }
  if (rootPath.value.trim() === "") {
    errors["rootPath"] = "请选择项目根目录";
  }
  if (description.value.length > MAX_DESCRIPTION_CHARS) {
    errors["description"] = `描述最多 ${MAX_DESCRIPTION_CHARS} 个字符`;
  }
  if (tags.value.length > MAX_TAGS) {
    errors["tags"] = `最多 ${MAX_TAGS} 个标签`;
  }
  return errors;
});

const serverField = computed(() => failure.value?.field ?? null);

function errorFor(field: string): string | null {
  if (touched.value && localErrors.value[field] !== undefined) {
    return localErrors.value[field] ?? null;
  }
  if (serverField.value === field && failure.value !== null) {
    return failure.value.message;
  }
  return null;
}

const isValid = computed(() => Object.keys(localErrors.value).length === 0);
const generalError = computed(() => {
  const error = failure.value;
  if (error === null) {
    return null;
  }
  const known = ["name", "rootPath", "description", "tags"];
  return error.field !== undefined && known.includes(error.field) ? null : error.message;
});

function reset(): void {
  const project = props.project;
  name.value = project?.name ?? "";
  rootPath.value = project?.rootPath ?? "";
  description.value = project?.description ?? "";
  tags.value = project === null ? [] : [...project.tags];
  failure.value = null;
  touched.value = false;
  submitting.value = false;
}

/* Only on the way in. Closing fades the panel out over its own beat, and
   resetting there would blank the fields the user is still watching leave. */
watch(
  () => [props.open, props.project],
  () => {
    if (props.open) {
      reset();
      window.setTimeout(() => {
        document.getElementById("project-name")?.focus();
      }, 0);
    }
  },
  { immediate: true },
);

const FOCUSABLE_SELECTOR =
  'button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';

function focusablesIn(root: HTMLElement | null): HTMLElement[] {
  if (root === null) {
    return [];
  }
  return [...root.querySelectorAll<HTMLElement>(FOCUSABLE_SELECTOR)].filter(
    (el) => !el.hasAttribute("disabled") && el.tabIndex !== -1,
  );
}

const dialogRoot = ref<HTMLFormElement | null>(null);

function requestClose(): void {
  if (submitting.value) {
    return;
  }
  emit("close");
}

function onKeydown(event: KeyboardEvent): void {
  if (!props.open) {
    return;
  }
  if (event.key === "Escape") {
    // An open SelectMenu takes this Esc; the dialog closes on the next one.
    if (hasOpenPopup(dialogRoot.value)) {
      return;
    }
    event.preventDefault();
    event.stopPropagation();
    if (!submitting.value) {
      requestClose();
    }
    return;
  }
  if (submitting.value || event.key !== "Tab") {
    return;
  }
  const items = focusablesIn(dialogRoot.value);
  if (items.length === 0) {
    return;
  }
  const first = items[0];
  const last = items[items.length - 1];
  const active = document.activeElement;
  if (event.shiftKey) {
    if (active === first || (active instanceof Node && !dialogRoot.value?.contains(active))) {
      event.preventDefault();
      last?.focus();
    }
  } else if (active === last || (active instanceof Node && !dialogRoot.value?.contains(active))) {
    event.preventDefault();
    first?.focus();
  }
}

onMounted(() => document.addEventListener("keydown", onKeydown, true));
onBeforeUnmount(() => document.removeEventListener("keydown", onKeydown, true));

async function browse(): Promise<void> {
  const selected = await pickDirectory(rootPath.value);
  if (selected !== null) {
    rootPath.value = selected;
    failure.value = null;
  }
}

async function submit(): Promise<void> {
  touched.value = true;
  if (!isValid.value || submitting.value) {
    return;
  }
  submitting.value = true;
  failure.value = null;
  const input = {
    name: name.value.trim(),
    rootPath: rootPath.value.trim(),
    description: description.value.trim(),
    tags: [...tags.value],
  };
  try {
    const project =
      props.project === null
        ? await projects.create(input)
        : await projects.update(props.project.id, input);
    emit("saved", project);
    emit("close");
  } catch (caught) {
    failure.value = toDaemonError(caught);
  } finally {
    submitting.value = false;
  }
}

// This dialog focuses its own field and traps Tab; also hand focus back to
// the control that opened it.
useDialogFocus({ isOpen: () => props.open, root: dialogRoot, trap: false, initialFocus: false });
</script>

<template>
  <Transition name="dialog">
    <div v-if="open" class="overlay" @click.self="requestClose">
      <form
        ref="dialogRoot"
        class="dialog card"
        role="dialog"
        aria-modal="true"
        :aria-label="title"
        @submit.prevent="submit"
      >
        <h2>{{ title }}</h2>

        <div class="field">
          <label for="project-name">名称</label>
          <input
            id="project-name"
            v-model="name"
            class="input"
            type="text"
            :maxlength="MAX_NAME_CHARS"
            :aria-invalid="errorFor('name') !== null"
            aria-describedby="project-name-error"
          />
          <p v-if="errorFor('name')" id="project-name-error" class="field-error">
            {{ errorFor("name") }}
          </p>
        </div>

        <div class="field">
          <label for="project-root">根目录</label>
          <div class="row">
            <input
              id="project-root"
              v-model="rootPath"
              class="input mono"
              type="text"
              spellcheck="false"
              :aria-invalid="errorFor('rootPath') !== null"
              aria-describedby="project-root-error"
            />
            <button type="button" class="button" @click="browse">选择目录…</button>
          </div>
          <p v-if="errorFor('rootPath')" id="project-root-error" class="field-error">
            {{ errorFor("rootPath") }}
          </p>
          <p v-else class="field-hint">目录必须已存在，且不能与其他项目重复。</p>
        </div>

        <div class="field">
          <label for="project-description">描述</label>
          <textarea
            id="project-description"
            v-model="description"
            class="textarea"
            :maxlength="MAX_DESCRIPTION_CHARS"
            :aria-invalid="errorFor('description') !== null"
          ></textarea>
          <p v-if="errorFor('description')" class="field-error">{{ errorFor("description") }}</p>
        </div>

        <div class="field">
          <label for="project-tags">标签</label>
          <TagsInput
            id="project-tags"
            v-model="tags"
            :max-tags="MAX_TAGS"
            :max-tag-length="MAX_TAG_CHARS"
            :invalid="errorFor('tags') !== null"
            described-by="project-tags-error"
          />
          <p v-if="errorFor('tags')" id="project-tags-error" class="field-error">
            {{ errorFor("tags") }}
          </p>
        </div>

        <p v-if="generalError" class="field-error" role="alert">{{ generalError }}</p>

        <div class="actions">
          <button type="button" class="button" :disabled="submitting" @click="requestClose">
            取消
          </button>
          <button type="submit" class="button button--primary" :disabled="submitting">
            {{ submitting ? "保存中…" : "保存" }}
          </button>
        </div>
      </form>
    </div>
  </Transition>
</template>

<style scoped>
.overlay {
  position: fixed;
  inset: 0;
  z-index: 50;
  display: grid;
  place-items: center;
  padding: var(--space-4);
  background: var(--overlay);
}

.dialog {
  display: grid;
  gap: var(--space-3);
  width: min(560px, 100%);
  max-height: calc(100vh - 64px);
  overflow-y: auto;
  padding: var(--space-4);
  box-shadow: var(--shadow-lg);
}

.actions {
  display: flex;
  justify-content: flex-end;
  gap: var(--space-2);
}
</style>
