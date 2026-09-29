<script setup lang="ts">
import { computed, onMounted, ref } from "vue";

import EmptyState from "./EmptyState.vue";
import HostMonitorPanel from "./HostMonitorPanel.vue";
import SessionFilePane from "./SessionFilePane.vue";
import SftpEditor from "./SftpEditor.vue";
import SftpFileManager from "./SftpFileManager.vue";
import SftpTransfersPanel from "./SftpTransfersPanel.vue";
import SshTerminal from "./SshTerminal.vue";
import TerminalCommandBar from "./TerminalCommandBar.vue";
import { useSftpStore } from "../stores/sftp";
import { useSshSessionsStore } from "../stores/sshSessions";
import { useWorkspaceTabsStore } from "../stores/workspaceTabs";

defineOptions({ name: "SshWorkspace" });

/**
 * 远程工作区：SSH 终端和显式打开的 SFTP 文件会话共用顶栏标签。
 * 终端侧栏的文件树不占标签。本机控制台在 /console，不和这里混排。
 * 嵌入「主机」页；无会话时显示空状态，引导从主机列表连接。
 */
const sshSessions = useSshSessionsStore();
const sftp = useSftpStore();
const workspace = useWorkspaceTabsStore();
const reconnectingId = ref<string | null>(null);

const hasSessions = computed(
  () => sshSessions.sessions.length > 0 || sftp.tabSessions.length > 0,
);

async function reconnectSsh(sessionId: string): Promise<void> {
  if (reconnectingId.value !== null) {
    return;
  }
  reconnectingId.value = sessionId;
  try {
    await sshSessions.reconnect(sessionId);
  } finally {
    reconnectingId.value = null;
  }
}

onMounted(() => {
  void sshSessions.ensureLoaded();
  void sftp.ensureLoaded();
});
</script>

<template>
  <section class="workspace">
    <EmptyState
      v-if="!hasSessions"
      title="还没有远程会话"
      description="从主机登记列表点击「连接」或「文件」，会话会显示在这里。"
    />

    <div v-else class="terminal-stage">
      <template v-for="session in sshSessions.sessions" :key="session.id">
        <div v-show="workspace.isSelected(`ssh:${session.id}`)" class="terminal-pane">
          <p v-if="session.state === 'failed'" class="session-notice" role="alert">
            连接失败：{{ session.error ?? "未知原因" }}
            <button
              type="button"
              class="button button--small"
              :disabled="reconnectingId !== null"
              @click="reconnectSsh(session.id)"
            >
              {{ reconnectingId === session.id ? "连接中…" : "连接" }}
            </button>
          </p>
          <p v-else-if="session.state === 'closed'" class="session-notice muted">
            会话已断开。输出仍可回看；关闭标签即可清理。
            <button
              type="button"
              class="button button--small"
              :disabled="reconnectingId !== null"
              @click="reconnectSsh(session.id)"
            >
              {{ reconnectingId === session.id ? "连接中…" : "连接" }}
            </button>
          </p>
          <div class="session-workspace">
            <SessionFilePane
              :host-id="session.hostId"
              :host-name="session.hostName"
              :cwd="sshSessions.cwdOf(session.id)"
              :active="workspace.isSelected(`ssh:${session.id}`)"
            />
            <SshTerminal
              class="workspace-term"
              :session="session"
              :active="workspace.isSelected(`ssh:${session.id}`)"
            />
            <div class="workspace-cmd">
              <TerminalCommandBar
                :session="session"
                :active="workspace.isSelected(`ssh:${session.id}`)"
              />
            </div>
            <HostMonitorPanel
              :session="session"
              :active="workspace.isSelected(`ssh:${session.id}`)"
            />
          </div>
        </div>
      </template>
      <template v-for="session in sftp.tabSessions" :key="session.id">
        <div
          v-show="workspace.isSelected(`sftp:${session.id}`)"
          class="manager-pane"
        >
          <SftpFileManager :session="session" />
        </div>
      </template>
      <SftpEditor v-if="sftp.editor !== null" />
      <SftpTransfersPanel />
    </div>
  </section>
</template>

<style scoped>
.workspace {
  display: grid;
  grid-template-rows: minmax(0, 1fr);
  height: 100%;
  min-height: 0;
}

.terminal-stage,
.terminal-pane,
.manager-pane {
  position: relative;
  height: 100%;
  min-height: 0;
}

.manager-pane {
  padding: var(--space-2);
}

.terminal-pane {
  display: grid;
  grid-template-rows: auto minmax(0, 1fr);
}

.session-workspace {
  display: grid;
  grid-template-columns: auto minmax(0, 1fr) auto;
  grid-template-rows: minmax(0, 1fr) auto;
  grid-template-areas:
    "files term monitor"
    "files cmd monitor";
  min-height: 0;
  height: 100%;
}

.session-workspace > :first-child {
  grid-area: files;
  min-height: 0;
}

.workspace-term {
  grid-area: term;
  min-width: 0;
  min-height: 0;
}

.workspace-cmd {
  grid-area: cmd;
  min-width: 0;
}

.session-workspace > :last-child {
  grid-area: monitor;
  min-height: 0;
}

/* A healthy session has no notice row; the terminal takes the full pane. */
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
