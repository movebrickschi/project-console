import { defineStore } from "pinia";
import { ref } from "vue";

export type WorkspaceTabKey = `ssh:${string}` | `sftp:${string}` | `shell:${string}`;

/**
 * 当前点中的工作区标签。本地控制台和 SSH/SFTP 分属两条标签栏，选中态仍共用
 * 一个 key，切侧栏时各自的当前会话还在。
 */
export const useWorkspaceTabsStore = defineStore("workspaceTabs", () => {
  const selectedKey = ref<WorkspaceTabKey | null>(null);

  function select(key: WorkspaceTabKey): void {
    selectedKey.value = key;
  }

  function isSelected(key: WorkspaceTabKey): boolean {
    return selectedKey.value === key;
  }

  function forget(key: WorkspaceTabKey): void {
    if (selectedKey.value === key) {
      selectedKey.value = null;
    }
  }

  return { selectedKey, select, isSelected, forget };
});
