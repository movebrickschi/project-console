<script setup lang="ts">
const props = defineProps<{
  modelValue: string[];
  maxArgs?: number;
}>();

const emit = defineEmits<{ "update:modelValue": [string[]] }>();

function update(index: number, value: string): void {
  emit(
    "update:modelValue",
    props.modelValue.map((argument, position) => (position === index ? value : argument)),
  );
}

function add(): void {
  if (props.modelValue.length >= (props.maxArgs ?? 256)) {
    return;
  }
  emit("update:modelValue", [...props.modelValue, ""]);
}

function removeAt(index: number): void {
  emit(
    "update:modelValue",
    props.modelValue.filter((_, position) => position !== index),
  );
}

function move(index: number, offset: number): void {
  const target = index + offset;
  if (target < 0 || target >= props.modelValue.length) {
    return;
  }
  const next = [...props.modelValue];
  const moved = next[index];
  const replaced = next[target];
  if (moved === undefined || replaced === undefined) {
    return;
  }
  next[index] = replaced;
  next[target] = moved;
  emit("update:modelValue", next);
}
</script>

<template>
  <div class="args">
    <p v-if="modelValue.length === 0" class="field-hint">
      没有参数。参数以结构化数组保存，不会经过 shell 拼接。
    </p>
    <div v-for="(argument, index) in modelValue" :key="index" class="row arg">
      <input
        class="input mono"
        type="text"
        spellcheck="false"
        :value="argument"
        :aria-label="`参数 ${index + 1}`"
        @input="update(index, ($event.target as HTMLInputElement).value)"
      />
      <button
        type="button"
        class="button button--icon"
        :aria-label="`上移参数 ${index + 1}`"
        :disabled="index === 0"
        @click="move(index, -1)"
      >
        ↑
      </button>
      <button
        type="button"
        class="button button--icon"
        :aria-label="`下移参数 ${index + 1}`"
        :disabled="index === modelValue.length - 1"
        @click="move(index, 1)"
      >
        ↓
      </button>
      <button
        type="button"
        class="button button--icon"
        :aria-label="`删除参数 ${index + 1}`"
        @click="removeAt(index)"
      >
        ×
      </button>
    </div>
    <button type="button" class="button button--small" @click="add">添加参数</button>
  </div>
</template>

<style scoped>
.args {
  display: grid;
  gap: var(--space-2);
  justify-items: start;
}

.arg {
  width: 100%;
}
</style>
