<script setup lang="ts">
import { onMounted } from "vue";

import SessionLauncher from "../components/SessionLauncher.vue";
import SftpEditor from "../components/SftpEditor.vue";
import SftpFileManager from "../components/SftpFileManager.vue";
import SftpTransfersPanel from "../components/SftpTransfersPanel.vue";
import { useSftpStore } from "../stores/sftp";

defineOptions({ name: "FileManagerView" });

/**
 * 文件工作区：没有会话时列出主机供点选，有会话时全幅文件管理器。
 */
const sftp = useSftpStore();

onMounted(() => {
  void sftp.ensureLoaded();
});
</script>

<template>
  <section class="view">
    <SessionLauncher v-if="sftp.tabSessions.length === 0" mode="sftp" />

    <div v-else class="manager-stage">
      <template v-for="session in sftp.tabSessions" :key="session.id">
        <div v-show="session.id === sftp.activeSessionId" class="manager-pane">
          <SftpFileManager :session="session" />
        </div>
      </template>
      <SftpEditor v-if="sftp.editor !== null" />
      <SftpTransfersPanel />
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

/* 编辑器与传输面板都以这里为定位上下文。 */
.manager-stage {
  position: relative;
  height: 100%;
  min-height: 0;
  padding: var(--space-2);
}

.manager-pane {
  height: 100%;
  min-height: 0;
}
</style>
