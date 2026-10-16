<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref } from "vue";
import { useDialogFocus } from "../composables/dialogFocus";

import { useTerminalCompleteStore } from "../stores/terminalComplete";
import { useTerminalShortcutsStore } from "../stores/terminalShortcuts";

const props = defineProps<{ open: boolean }>();
const emit = defineEmits<{ close: [] }>();

const shortcuts = useTerminalShortcutsStore();
const complete = useTerminalCompleteStore();

function onKeydown(event: KeyboardEvent): void {
  if (!props.open || event.key !== "Escape") {
    return;
  }
  event.preventDefault();
  event.stopPropagation();
  emit("close");
}

onMounted(() => document.addEventListener("keydown", onKeydown, true));
onBeforeUnmount(() => document.removeEventListener("keydown", onKeydown, true));

const focusRoot = ref<HTMLElement | null>(null);
// Move focus in on open, keep Tab inside, and hand focus back on close, so
// keys stop reaching the terminal underneath.
useDialogFocus({ isOpen: () => props.open, root: focusRoot });
</script>

<template>
  <Transition name="dialog">
    <div v-if="open" class="overlay" @click.self="emit('close')">
      <div ref="focusRoot" class="dialog card" role="dialog" aria-modal="true" aria-labelledby="terminal-shortcuts-title">
        <h2 id="terminal-shortcuts-title">终端快捷键</h2>
        <p class="muted dialog-lead">
          默认按 PuTTY / Xshell 习惯：选中即复制，右击粘贴，Ctrl+C 向远端发送中断。
        </p>

        <fieldset class="choice">
          <legend>复制</legend>
          <label class="checkbox">
            <input v-model="shortcuts.settings.copyOnSelect" type="checkbox" />
            选中即复制
          </label>
          <p class="field-hint">拖选文本后自动写入剪贴板，不必再按复制键。</p>
          <label class="checkbox">
            <input v-model="shortcuts.settings.copyOnCtrlShiftC" type="checkbox" />
            Ctrl+Shift+C 复制
          </label>
          <label class="checkbox">
            <input v-model="shortcuts.settings.copyOnCtrlC" type="checkbox" />
            Ctrl+C 复制（有选区时）
          </label>
          <p class="field-hint">有选区则复制并取消选中；无选区时仍按下面的中断设置处理。</p>
        </fieldset>

        <fieldset class="choice">
          <legend>粘贴</legend>
          <label class="checkbox">
            <input v-model="shortcuts.settings.pasteOnRightClick" type="checkbox" />
            鼠标右击粘贴
          </label>
          <label class="checkbox">
            <input v-model="shortcuts.settings.pasteOnMiddleClick" type="checkbox" />
            鼠标中键粘贴
          </label>
          <label class="checkbox">
            <input v-model="shortcuts.settings.pasteOnCtrlShiftV" type="checkbox" />
            Ctrl+Shift+V 粘贴
          </label>
          <label class="checkbox">
            <input v-model="shortcuts.settings.pasteOnCtrlV" type="checkbox" />
            Ctrl+V 粘贴
          </label>
          <p class="field-hint">打开 Ctrl+V 粘贴后，远端将收不到 Ctrl+V（例如 vim 的块选）。</p>
        </fieldset>

        <fieldset class="choice">
          <legend>中断</legend>
          <label class="checkbox">
            <input v-model="shortcuts.settings.ctrlCInterrupt" type="checkbox" />
            Ctrl+C 发送中断（退出当前命令）
          </label>
          <p class="field-hint">向远端发送 SIGINT。选中即复制开启时，不必占用 Ctrl+C 来复制。</p>
        </fieldset>

        <fieldset class="choice">
          <legend>查找</legend>
          <p class="field-hint">
            Ctrl+F 在当前终端缓冲区查找并高亮，不会发给远端。Enter / F3 下一个，Shift+Enter 上一个，Esc
            关闭。
          </p>
        </fieldset>

        <fieldset class="choice">
          <legend>命令补全</legend>
          <label class="checkbox">
            <input v-model="complete.settings.enabled" type="checkbox" />
            输入时在光标旁显示补全
          </label>
          <p class="field-hint">匹配本机历史、常见选项和远程路径。↑/↓ 选择，Tab 写入，Esc 关闭。</p>
          <label class="checkbox">
            <input v-model="complete.settings.history" type="checkbox" :disabled="!complete.settings.enabled" />
            历史命令
          </label>
          <label class="checkbox">
            <input v-model="complete.settings.flags" type="checkbox" :disabled="!complete.settings.enabled" />
            选项与子命令
          </label>
          <label class="checkbox">
            <input v-model="complete.settings.paths" type="checkbox" :disabled="!complete.settings.enabled" />
            远程路径
          </label>
        </fieldset>

        <fieldset class="choice">
          <legend>命令栏</legend>
          <p class="field-hint">
            底部命令栏：↑↓ 浏览历史，←→ 选字段替换，点「路径」插入远程路径后回车发送。
          </p>
        </fieldset>

        <div class="dialog-actions">
          <button type="button" class="button" @click="shortcuts.reset()">恢复默认</button>
          <span class="spacer"></span>
          <button type="button" class="button button--primary" @click="emit('close')">关闭</button>
        </div>
      </div>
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
  width: min(480px, 100%);
  max-height: calc(100vh - 64px);
  overflow-y: auto;
  padding: var(--space-4);
  box-shadow: var(--shadow-lg);
}

.dialog-lead {
  font-size: 13px;
}

.choice {
  display: grid;
  gap: var(--space-1);
  margin: 0;
  padding: 0;
  border: none;
}

.choice legend {
  padding: 0;
  margin-bottom: var(--space-1);
  color: var(--text-muted);
  font-size: 12px;
  font-weight: 650;
  letter-spacing: 0.02em;
}

.dialog-actions {
  display: flex;
  align-items: center;
  gap: var(--space-2);
}
</style>
