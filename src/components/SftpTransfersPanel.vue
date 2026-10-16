<script setup lang="ts">
import { computed } from "vue";

import type { SftpTransfer } from "../api/generated";
import { useSftpStore } from "../stores/sftp";
import { formatBytes } from "../utils/format";

/**
 * 悬浮在文件页角落的传输列表：进行中的显示进度条，完成/失败的短暂
 * 保留，可一键清除。没有任何记录时整个面板不渲染。
 */
const sftp = useSftpStore();

const hasFinished = computed(() =>
  sftp.transfers.some((transfer) => transfer.state !== "running"),
);

function directionLabel(transfer: SftpTransfer): string {
  switch (transfer.kind) {
    case "upload":
      return "上传";
    case "download":
      return "下载";
    case "packUpload":
      return "打包上传";
    case "packDownload":
      return "打包下载";
    default:
      return "传输";
  }
}

function stateLabel(transfer: SftpTransfer): string {
  switch (transfer.state) {
    case "running":
      return "进行中";
    case "done":
      return "已完成";
    case "cancelled":
      return "已取消";
    default:
      return "失败";
  }
}

function percentOf(transfer: SftpTransfer): number | null {
  if (transfer.totalBytes === null || transfer.totalBytes === 0) {
    return transfer.state === "done" ? 100 : null;
  }
  return Math.min(100, Math.round((transfer.transferredBytes / transfer.totalBytes) * 100));
}

function progressText(transfer: SftpTransfer): string {
  const transferred = formatBytes(transfer.transferredBytes);
  if (transfer.totalBytes === null) {
    return transferred;
  }
  return `${transferred} / ${formatBytes(transfer.totalBytes)}`;
}
</script>

<template>
  <div v-if="sftp.transfers.length > 0" class="transfers card" aria-label="文件传输列表">
    <header class="transfers-header">
      <strong>传输</strong>
      <button v-if="hasFinished" type="button" class="button transfers-clear" @click="sftp.clearFinishedTransfers()">
        清除已结束
      </button>
    </header>
    <ul class="transfers-list">
      <li v-for="transfer in sftp.transfers" :key="transfer.id" class="transfer">
        <div class="transfer-title">
          <span class="transfer-kind" :data-kind="transfer.kind" aria-hidden="true">
            {{ transfer.kind === "download" || transfer.kind === "packDownload" ? "↓" : "↑" }}
          </span>
          <span class="transfer-name" :title="transfer.remotePath">{{ transfer.fileName }}</span>
          <span
            class="transfer-state"
            :data-state="transfer.state"
          >
            {{ directionLabel(transfer) }} · {{ stateLabel(transfer) }}
          </span>
        </div>
        <div v-if="transfer.state === 'running'" class="transfer-bar" role="progressbar"
          :aria-valuenow="percentOf(transfer) ?? undefined" aria-valuemin="0" aria-valuemax="100">
          <div
            class="transfer-bar-fill"
            :class="{ 'transfer-bar-fill--unknown': percentOf(transfer) === null }"
            :style="percentOf(transfer) === null ? {} : { width: `${percentOf(transfer)}%` }"
          ></div>
        </div>
        <p class="transfer-detail muted">
          {{ progressText(transfer) }}
          <button
            v-if="transfer.state === 'running'"
            type="button"
            class="button transfer-cancel"
            :aria-label="`取消传输「${transfer.fileName}」`"
            @click="sftp.cancelTransfer(transfer.id)"
          >
            取消
          </button>
          <button
            v-else-if="transfer.state === 'failed' || transfer.state === 'cancelled'"
            type="button"
            class="button transfer-cancel"
            :aria-label="`重试传输「${transfer.fileName}」`"
            @click="sftp.retryTransfer(transfer.id)"
          >
            重试
          </button>
        </p>
        <p v-if="transfer.error !== null" class="transfer-error">{{ transfer.error }}</p>
      </li>
    </ul>
  </div>
</template>

<style scoped>
.transfers {
  position: absolute;
  right: var(--space-3);
  bottom: var(--space-3);
  z-index: 20;
  display: grid;
  gap: var(--space-2);
  width: min(340px, calc(100% - 2 * var(--space-3)));
  max-height: 45%;
  padding: var(--space-3);
  overflow-y: auto;
  box-shadow: var(--shadow-lg);
}

.transfers-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  font-size: 12px;
}

.transfers-clear {
  padding: 2px var(--space-2);
  font-size: 11px;
}

.transfers-list {
  display: grid;
  gap: var(--space-2);
  margin: 0;
  padding: 0;
  list-style: none;
}

.transfer {
  display: grid;
  gap: 4px;
  padding: var(--space-2);
  border: none;
  border-radius: var(--radius-sm);
  background: var(--surface-control);
}

.transfer-title {
  display: flex;
  align-items: center;
  gap: var(--space-1);
  min-width: 0;
  font-size: 12px;
}

.transfer-kind {
  flex: none;
  font-weight: 700;
}

.transfer-kind[data-kind="upload"] {
  color: var(--state-running);
}

.transfer-kind[data-kind="download"] {
  color: var(--accent);
}

.transfer-name {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  font-weight: 600;
  white-space: nowrap;
  text-overflow: ellipsis;
}

.transfer-state {
  flex: none;
  font-size: 11px;
  color: var(--text-muted);
}

.transfer-state[data-state="failed"] {
  color: var(--state-error);
}

.transfer-state[data-state="done"] {
  color: var(--state-running);
}

.transfer-state[data-state="cancelled"] {
  color: var(--text-muted);
}

.transfer-bar {
  height: 4px;
  overflow: hidden;
  border-radius: 2px;
  background: var(--surface-hover);
}

.transfer-bar-fill {
  height: 100%;
  border-radius: 2px;
  background: var(--accent);
  transition: width var(--transition);
}

/* 总大小未知时显示不定长滚动条。 */
.transfer-bar-fill--unknown {
  width: 30%;
  animation: transfer-indeterminate 1.2s ease-in-out infinite;
}

@keyframes transfer-indeterminate {
  0% {
    transform: translateX(-100%);
  }

  100% {
    transform: translateX(430%);
  }
}

.transfer-detail {
  font-size: 11px;
}

.transfer-error {
  font-size: 11px;
  color: var(--state-error);
  overflow-wrap: anywhere;
}
.transfer-cancel {
  margin-left: var(--space-2);
  padding: 0 var(--space-2);
  font-size: 12px;
}
</style>
