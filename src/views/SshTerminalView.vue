<script setup lang="ts">
import { onMounted } from "vue";
import { useRouter } from "vue-router";

defineOptions({ name: "SshTerminalView" });

/** 远程工作区已并入「主机」页；保留此路由名以便旧链接重定向。 */
const router = useRouter();

onMounted(() => {
  void router.replace({ name: "hosts" });
});
</script>

<template>
  <div class="redirect" aria-live="polite">正在打开主机工作区…</div>
</template>

<style scoped>
.redirect {
  display: grid;
  place-items: center;
  height: 100%;
  color: var(--text-muted);
  font-size: 13px;
}
</style>
