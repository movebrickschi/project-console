<script setup lang="ts">
import { computed, onMounted, ref } from "vue";

import { toDaemonError } from "../api/errors";
import EmptyState from "../components/EmptyState.vue";
import ShellTerminal from "../components/ShellTerminal.vue";
import { useShellSessionsStore } from "../stores/shellSessions";
import { useUiStore } from "../stores/ui";
import { useWorkspaceTabsStore } from "../stores/workspaceTabs";

defineOptions({ name: "LocalConsoleView" });

/**
 * 本机 PTY 工作区。和 SSH 终端拆开：各自一条标签栏，互不混排。
 */
const shellSessions = useShellSessionsStore();
const workspace = useWorkspaceTabsStore();
const ui = useUiStore();
const opening = ref(false);
const reconnectingId = ref<string | null>(null);

const hasSessions = computed(() => shellSessions.sessions.length > 0);

onMounted(() => {
  void shellSessions.ensureLoaded();
});


async function reconnectConsole(sessionId: string): Promise<void> {
  if (reconnectingId.value !== null) {
    return;
  }
  reconnectingId.value = sessionId;
  try {
    await shellSessions.reconnect(sessionId);
  } finally {
    reconnectingId.value = null;
  }
}

async function openConsole(): Promise<void> {
  if (opening.value) {
    return;
  }
  opening.value = true;
  try {
    await shellSessions.open();
  } catch (caught) {
    ui.reportError(toDaemonError(caught), "打开本地控制台失败");
  } finally {
    opening.value = false;
  }
}
</script>

<template>
  <section class="view">
    <div v-if="!hasSessions" class="empty-stage">
      <EmptyState title="还没有本地控制台" description="打开本机 PowerShell。关掉窗口不会中断，会话由守护进程接着跑。">
        <button
          type="button"
          class="button button--primary"
          :disabled="opening"
          @click="openConsole"
        >
          {{ opening ? "打开中…" : "打开本地控制台" }}
        </button>
      </EmptyState>
    </div>

    <div v-else class="terminal-stage">
      <template v-for="session in shellSessions.sessions" :key="session.id">
        <div v-show="workspace.isSelected(`shell:${session.id}`)" class="terminal-pane">
          <p v-if="session.state === 'failed'" class="session-notice" role="alert">
            启动失败：{{ session.error ?? "未知原因" }}
            <button
              type="button"
              class="button button--small"
              :disabled="reconnectingId !== null"
              @click="reconnectConsole(session.id)"
            >
              {{ reconnectingId === session.id ? "连接中…" : "连接" }}
            </button>
          </p>
          <p v-else-if="session.state === 'closed'" class="session-notice muted">
            控制台已退出。输出仍可回看；关闭标签即可清理。
            <button
              type="button"
              class="button button--small"
              :disabled="reconnectingId !== null"
              @click="reconnectConsole(session.id)"
            >
              {{ reconnectingId === session.id ? "连接中…" : "连接" }}
            </button>
          </p>
          <ShellTerminal
            :session="session"
            :active="workspace.isSelected(`shell:${session.id}`)"
            @reconnect="reconnectConsole(session.id)"
          />
        </div>
      </template>
    </div>
  </section>
</template>

<style scoped>
.view {
  display: grid;
  grid-template-rows: minmax(0, 1fr);
  height: 100%;
  min-height: 0;
}

.empty-stage,
.terminal-stage,
.terminal-pane {
  height: 100%;
  min-width: 0;
  min-height: 0;
}

.terminal-stage {
  overflow: hidden;
}

.empty-stage {
  display: grid;
  place-items: center;
  padding: var(--space-6);
}

.terminal-pane {
  display: grid;
  width: 100%;
  min-width: 0;
  overflow: hidden;
  grid-template-rows: auto minmax(0, 1fr);
}

.terminal-pane:not(:has(.session-notice)) {
  grid-template-rows: minmax(0, 1fr);
}

.session-notice {
  margin: var(--space-2) var(--space-3) 0;
  padding: var(--space-2) var(--space-3);
  border-radius: var(--radius-sm);
  background: var(--state-error-soft);
  color: var(--state-error);
  font-size: 12px;
}

.session-notice.muted {
  background: var(--surface-sunken);
  color: var(--text-muted);
}

.session-notice .button {
  margin-left: var(--space-2);
}
</style>
