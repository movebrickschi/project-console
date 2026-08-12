<script setup lang="ts">
import { computed } from "vue";

import { useConnectionStore } from "../stores/connection";

const connection = useConnectionStore();

const badgeClass = computed(() => `badge badge--${connection.stateVariant}`);
const detail = computed(() => {
  const status = connection.status;
  if (status.state === "connected") {
    return status.daemonVersion === null ? null : `daemon ${status.daemonVersion}`;
  }
  return status.message;
});
</script>

<template>
  <div class="connection">
    <span :class="badgeClass" role="status">
      <span class="badge-dot" aria-hidden="true"></span>
      {{ connection.stateLabel }}
    </span>
    <span v-if="detail" class="muted truncate connection-detail" :title="detail">
      {{ detail }}
    </span>
    <button
      v-if="!connection.isConnected"
      type="button"
      class="button button--small"
      @click="connection.reconnect()"
    >
      重新连接
    </button>
  </div>
</template>

<style scoped>
.connection {
  display: flex;
  align-items: center;
  gap: var(--space-2);
  min-width: 0;
}

.connection-detail {
  max-width: 260px;
  font-size: 12px;
}
</style>
