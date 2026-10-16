import { defineStore } from "pinia";
import { ref, watch } from "vue";

import { api } from "../api/client";
import { toDaemonError, type DaemonError } from "../api/errors";
import type {
  Command,
  CommandId,
  CreateCommandParams,
  DetectedCommand,
  ProjectId,
  UpdateCommandParams,
} from "../api/generated";
import { useConnectionStore } from "./connection";
import { useUiStore } from "./ui";

/** Command definitions grouped by project. */
export const useCommandsStore = defineStore("commands", () => {
  const ui = useUiStore();
  const connection = useConnectionStore();

  const byProject = ref<Record<string, Command[]>>({});
  const loading = ref<Record<string, boolean>>({});
  const error = ref<DaemonError | null>(null);

  function sorted(commands: Command[]): Command[] {
    return [...commands].sort((left, right) => {
      if (left.sortOrder !== right.sortOrder) {
        return left.sortOrder - right.sortOrder;
      }
      return left.name.localeCompare(right.name);
    });
  }

  function list(projectId: ProjectId): Command[] {
    return byProject.value[projectId] ?? [];
  }

  function find(commandId: CommandId): Command | null {
    for (const commands of Object.values(byProject.value)) {
      const match = commands.find((command) => command.id === commandId);
      if (match !== undefined) {
        return match;
      }
    }
    return null;
  }

  function isLoading(projectId: ProjectId): boolean {
    return loading.value[projectId] === true;
  }

  async function load(projectId: ProjectId): Promise<void> {
    loading.value[projectId] = true;
    try {
      const result = await api.listCommands({ projectId });
      byProject.value[projectId] = sorted(result.items);
      error.value = null;
    } catch (caught) {
      error.value = toDaemonError(caught);
    } finally {
      loading.value[projectId] = false;
    }
  }

  const loadFlights = new Map<ProjectId, Promise<void>>();

  /**
   * Loads a project's commands once. A caller arriving mid-load waits for it
   * instead of returning early with an empty list (the Runs view walks every
   * project and used to miss commands another view was already loading).
   */
  async function ensureLoaded(projectId: ProjectId): Promise<void> {
    if (byProject.value[projectId] !== undefined) {
      return;
    }
    let flight = loadFlights.get(projectId);
    if (flight === undefined) {
      flight = load(projectId).finally(() => {
        loadFlights.delete(projectId);
      });
      loadFlights.set(projectId, flight);
    }
    await flight;
  }

  function upsert(command: Command): void {
    const existing = byProject.value[command.projectId] ?? [];
    const next = existing.filter((item) => item.id !== command.id);
    next.push(command);
    byProject.value[command.projectId] = sorted(next);
  }

  async function create(params: CreateCommandParams): Promise<Command> {
    const result = await api.createCommand(params);
    upsert(result.command);
    ui.notify("success", `已创建命令「${result.command.name}」`);
    return result.command;
  }

  async function update(params: UpdateCommandParams): Promise<Command> {
    const result = await api.updateCommand(params);
    upsert(result.command);
    ui.notify("success", "命令已更新");
    return result.command;
  }

  async function remove(projectId: ProjectId, commandId: CommandId): Promise<void> {
    await api.deleteCommand({ commandId });
    byProject.value[projectId] = list(projectId).filter((command) => command.id !== commandId);
    ui.notify("success", "命令已删除");
  }

  /**
   * Asks the daemon what the project's own manifests say it can run.
   *
   * Results are never cached: a manifest changes without the console hearing
   * about it, and a stale suggestion is worse than a slightly slower dialog.
   */
  async function detect(projectId: ProjectId): Promise<DetectedCommand[]> {
    const result = await api.detectCommands({ projectId });
    return result.items;
  }

  /** Persists a new order; the daemon rewrites sort keys in one transaction. */
  async function reorder(projectId: ProjectId, commandIds: CommandId[]): Promise<void> {
    const previous = list(projectId);
    const lookup = new Map(previous.map((command) => [command.id, command]));
    byProject.value[projectId] = commandIds.flatMap((id, index) => {
      const command = lookup.get(id);
      return command === undefined ? [] : [{ ...command, sortOrder: index }];
    });
    try {
      await api.reorderCommands({ projectId, commandIds });
    } catch (caught) {
      byProject.value[projectId] = previous;
      throw caught;
    }
  }

  connection.addEventListener((notification) => {
    switch (notification.type) {
      case "command.created":
      case "command.updated":
        upsert(notification.payload.command);
        break;
      case "command.deleted": {
        const { projectId, commandId } = notification.payload;
        if (byProject.value[projectId] !== undefined) {
          byProject.value[projectId] = list(projectId).filter(
            (command) => command.id !== commandId,
          );
        }
        break;
      }
      case "command.reordered": {
        const { projectId } = notification.payload;
        if (byProject.value[projectId] !== undefined) {
          void load(projectId);
        }
        break;
      }
      default:
        break;
    }
  });

  watch(
    () => connection.sessionEpoch,
    () => {
      for (const projectId of Object.keys(byProject.value)) {
        void load(projectId);
      }
    },
  );

  return {
    byProject,
    error,
    list,
    find,
    isLoading,
    load,
    ensureLoaded,
    create,
    update,
    remove,
    detect,
    reorder,
  };
});
