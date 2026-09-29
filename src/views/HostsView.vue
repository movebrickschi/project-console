<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { storeToRefs } from "pinia";

import HostsRegistry from "../components/HostsRegistry.vue";
import SshWorkspace from "../components/SshWorkspace.vue";
import { useHostsDrawerStore } from "../stores/hostsDrawer";
import { useHostsStore } from "../stores/hosts";
import { useSftpStore } from "../stores/sftp";
import { useSshSessionsStore } from "../stores/sshSessions";

defineOptions({ name: "HostsView" });

const sshSessions = useSshSessionsStore();
const sftp = useSftpStore();
const hosts = useHostsStore();
const hostsDrawer = useHostsDrawerStore();
const { open: drawerOpen } = storeToRefs(hostsDrawer);

const hasWorkspaceSessions = computed(
  () => sshSessions.sessions.length > 0 || sftp.tabSessions.length > 0,
);

const drawerRoot = ref<HTMLElement | null>(null);
const closeDrawerButton = ref<HTMLButtonElement | null>(null);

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

function closeDrawer(): void {
  hostsDrawer.closeDrawer();
}

function onSessionOpened(): void {
  closeDrawer();
}

/** Confirm/form overlays rendered inside the drawer; let them own Escape/Tab. */
function hasNestedOverlay(): boolean {
  const root = drawerRoot.value;
  if (root === null) {
    return false;
  }
  // Ignore overlays mid leave-transition — their open flag is already false, so
  // they no longer handle Escape; treat the drawer as free to close.
  return [...root.querySelectorAll(".overlay")].some(
    (el) =>
      !el.classList.contains("dialog-leave-active") &&
      !el.classList.contains("dialog-leave-to"),
  );
}

function onKeydown(event: KeyboardEvent): void {
  if (!drawerOpen.value) {
    return;
  }
  if (hasNestedOverlay()) {
    return;
  }
  if (event.key === "Escape") {
    // First Escape clears an active search draft; second (or empty) closes.
    const active = document.activeElement;
    if (
      active instanceof HTMLInputElement &&
      active.id === "host-search-drawer" &&
      hosts.query !== ""
    ) {
      event.preventDefault();
      event.stopPropagation();
      hosts.query = "";
      return;
    }
    event.preventDefault();
    event.stopPropagation();
    closeDrawer();
    return;
  }
  if (event.key !== "Tab") {
    return;
  }
  const items = focusablesIn(drawerRoot.value);
  if (items.length === 0) {
    return;
  }
  const first = items[0];
  const last = items[items.length - 1];
  const active = document.activeElement;
  if (event.shiftKey) {
    if (active === first || (active instanceof Node && !drawerRoot.value?.contains(active))) {
      event.preventDefault();
      last?.focus();
    }
  } else if (active === last || (active instanceof Node && !drawerRoot.value?.contains(active))) {
    event.preventDefault();
    first?.focus();
  }
}

onMounted(() => document.addEventListener("keydown", onKeydown, true));
onBeforeUnmount(() => {
  document.removeEventListener("keydown", onKeydown, true);
  hostsDrawer.closeDrawer();
});

watch(hasWorkspaceSessions, (has, had) => {
  if (has !== had) {
    // Entering or leaving workspace mode: keep the drawer closed.
    hostsDrawer.closeDrawer();
  }
});

watch(drawerOpen, (open) => {
  if (open) {
    window.setTimeout(() => {
      // Prefer search so the user can filter hosts immediately (launcher-style).
      const search = document.getElementById("host-search-drawer");
      if (search instanceof HTMLElement) {
        search.focus();
        return;
      }
      closeDrawerButton.value?.focus();
    }, 0);
    return;
  }
  window.setTimeout(() => {
    document.querySelector<HTMLElement>("[data-hosts-drawer-trigger]")?.focus();
  }, 0);
});
</script>

<template>
  <section class="hosts-page" :class="{ 'hosts-page--workspace': hasWorkspaceSessions }">
    <HostsRegistry v-if="!hasWorkspaceSessions" class="hosts-registry-page" />

    <template v-else>
      <div class="hosts-workspace">
        <SshWorkspace />
      </div>

      <Transition name="hosts-drawer">
        <div
          v-if="drawerOpen"
          class="hosts-drawer-backdrop"
          @click.self="closeDrawer"
        >
          <aside
            id="hosts-drawer"
            ref="drawerRoot"
            class="hosts-drawer"
            role="dialog"
            aria-modal="true"
            aria-label="主机列表"
          >
            <header class="hosts-drawer-header">
              <h2>主机列表</h2>
              <button
                ref="closeDrawerButton"
                type="button"
                class="button"
                aria-label="关闭主机列表"
                @click="closeDrawer"
              >
                关闭
              </button>
            </header>
            <HostsRegistry embedded @session-opened="onSessionOpened" />
          </aside>
        </div>
      </Transition>
    </template>
  </section>
</template>

<style scoped>
.hosts-page {
  position: relative;
  display: grid;
  grid-template-rows: minmax(0, 1fr);
  height: 100%;
  min-height: 0;
  overflow: hidden;
}

.hosts-page--workspace {
  grid-template-rows: minmax(0, 1fr);
}

.hosts-registry-page {
  min-height: 0;
  height: 100%;
}

.hosts-workspace {
  min-height: 0;
  min-width: 0;
  overflow: hidden;
  background: var(--surface-app);
}

.hosts-drawer-backdrop {
  position: absolute;
  inset: 0;
  z-index: 40;
  display: flex;
  justify-content: flex-start;
  background: var(--overlay);
}

.hosts-drawer {
  display: flex;
  flex-direction: column;
  width: min(400px, 90vw);
  max-width: 90vw;
  height: 100%;
  min-height: 0;
  background: var(--surface-raised);
  box-shadow: var(--shadow-lg);
  overflow: hidden;
}

.hosts-drawer-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-2);
  flex-shrink: 0;
  padding: var(--space-3) var(--space-3) var(--space-2);
  border-bottom: 1px solid var(--line-soft);
}

.hosts-drawer-header h2 {
  margin: 0;
  font-size: 15px;
  color: var(--text-strong);
}

.hosts-drawer-enter-active .hosts-drawer,
.hosts-drawer-leave-active .hosts-drawer {
  transition: transform var(--duration-2) var(--ease-out);
}

.hosts-drawer-enter-active,
.hosts-drawer-leave-active {
  transition: opacity var(--duration-2) var(--ease-out);
}

.hosts-drawer-enter-from,
.hosts-drawer-leave-to {
  opacity: 0;
}

.hosts-drawer-enter-from .hosts-drawer,
.hosts-drawer-leave-to .hosts-drawer {
  transform: translateX(-100%);
}
</style>
