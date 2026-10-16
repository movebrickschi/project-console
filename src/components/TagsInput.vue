<script setup lang="ts">
import { ref } from "vue";

const props = withDefaults(
  defineProps<{
    modelValue: string[];
    id?: string;
    maxTags?: number;
    maxTagLength?: number;
    invalid?: boolean;
    describedBy?: string;
  }>(),
  { maxTags: 20, maxTagLength: 50, invalid: false },
);

const emit = defineEmits<{ "update:modelValue": [string[]] }>();

const draft = ref("");

function commit(): void {
  const candidate = draft.value.trim();
  draft.value = "";
  if (candidate === "") {
    return;
  }
  const normalized = candidate.slice(0, props.maxTagLength);
  const exists = props.modelValue.some(
    (tag) => tag.toLocaleLowerCase() === normalized.toLocaleLowerCase(),
  );
  if (exists || props.modelValue.length >= props.maxTags) {
    return;
  }
  emit("update:modelValue", [...props.modelValue, normalized]);
}

function removeAt(index: number): void {
  emit(
    "update:modelValue",
    props.modelValue.filter((_, position) => position !== index),
  );
}

function onKeydown(event: KeyboardEvent): void {
  // An IME is still composing (Chinese input): Enter picks the candidate,
  // it must not submit a half-typed value.
  if (event.isComposing || event.keyCode === 229) {
    return;
  }
  if (event.key === "Enter" || event.key === ",") {
    event.preventDefault();
    commit();
    return;
  }
  if (event.key === "Backspace" && draft.value === "" && props.modelValue.length > 0) {
    removeAt(props.modelValue.length - 1);
  }
}
</script>

<template>
  <div class="tags" :class="{ 'tags--invalid': invalid }">
    <!-- No `tag`, so the chips stay direct children of the flex row they wrap in. -->
    <TransitionGroup name="chip">
      <span v-for="(tag, index) in modelValue" :key="tag" class="tag tag--removable">
        {{ tag }}
        <button
          type="button"
          class="tag-remove"
          :aria-label="`移除标签 ${tag}`"
          @click="removeAt(index)"
        >
          ×
        </button>
      </span>
    </TransitionGroup>
    <input
      :id="id"
      v-model="draft"
      class="tags-input"
      type="text"
      placeholder="输入标签后按回车"
      :aria-invalid="invalid"
      :aria-describedby="describedBy"
      @keydown="onKeydown"
      @blur="commit"
    />
  </div>
</template>

<style scoped>
.tags {
  /* A chip on its way out leaves the flow so the row closes up around it. */
  position: relative;
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-1);
  min-height: 32px;
  padding: 4px var(--space-2);
  border: 1px solid transparent;
  border-radius: var(--radius-sm);
  background: var(--surface-control);
}

.tags--invalid {
  border-color: var(--state-error);
}

.tag--removable {
  padding-right: 2px;
}

/* This was the one control in the app with no hover state: a bare × that gave
   no sign it was the thing about to delete the tag rather than part of it. */
.tag-remove {
  border: none;
  border-radius: 50%;
  background: none;
  color: inherit;
  cursor: pointer;
  font-size: 13px;
  line-height: 1;
  padding: 0 3px;
  transition:
    background var(--transition),
    color var(--transition);
}

.tag-remove:hover {
  color: var(--state-error);
  background: var(--state-error-soft);
}

/* Typing a tag is a fast, repeated action, so a chip lands rather than fades:
   the pop is what tells you the word became a tag instead of staying text. */
.chip-enter-active {
  transition:
    opacity var(--duration-1) var(--ease-out),
    transform var(--duration-2) var(--ease-spring);
}

.chip-leave-active {
  position: absolute;
  transition:
    opacity var(--duration-1) var(--ease-in),
    transform var(--duration-1) var(--ease-in);
}

.chip-enter-from,
.chip-leave-to {
  opacity: 0;
  transform: scale(0.8);
}

.chip-move {
  transition: transform var(--duration-2) var(--ease-out);
}

.tags-input {
  flex: 1;
  min-width: 140px;
  border: none;
  background: none;
  outline: none;
}
</style>
