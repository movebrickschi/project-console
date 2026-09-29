import { defineStore } from "pinia";
import { ref } from "vue";

/**
 * Open state for the hosts list drawer. WorkspaceTabBar only toggles it;
 * HostsView owns the panel, focus trap, and Escape handling.
 */
export const useHostsDrawerStore = defineStore("hostsDrawer", () => {
  const open = ref(false);

  function openDrawer(): void {
    open.value = true;
  }

  function closeDrawer(): void {
    open.value = false;
  }

  function toggle(): void {
    open.value = !open.value;
  }

  return { open, openDrawer, closeDrawer, toggle };
});
