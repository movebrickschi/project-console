<script setup lang="ts">
import { computed } from "vue";

import type { Run, RunState } from "../api/generated";
import { isActiveRun, runOutcomeLabel, runSucceeded } from "../stores/runs";

const props = defineProps<{ run: Run | null; inspectable?: boolean }>();
const emit = defineEmits<{ inspect: [] }>();

const VARIANTS: Record<RunState, string> = {
  starting: "warn",
  running: "running",
  stopping: "warn",
  restarting: "warn",
  exited: "stopped",
  failed: "error",
};

const label = computed(() => runOutcomeLabel(props.run));
/** Whether the badge itself opens the run's log.
 *
 * A run that never happened has no log behind it, so the shortcut only appears
 * once there is something to read. It also stays opt-in per call site: the runs
 * view renders this badge *inside* the button that selects a command, and a
 * button nested in a button leaves the outer one unclickable. */
const interactive = computed(() => props.inspectable === true && props.run !== null);

const badgeClass = computed(() => {
  const run = props.run;
  if (run === null) {
    return "badge badge--idle";
  }
  // A finished run used to share the green of a live one, which made a whole
  // list of exited commands look like it was still up.
  const variant = runSucceeded(run) ? "done" : VARIANTS[run.state];
  const base = `badge badge--${variant}`;
  return interactive.value ? `${base} badge--link` : base;
});
const dotClass = computed(() => {
  const run = props.run;
  if (run === null) {
    return "badge-dot badge-dot--hollow";
  }
  return isActiveRun(run) ? "badge-dot badge-dot--live" : "badge-dot";
});
const title = computed(() => {
  const run = props.run;
  if (run === null) {
    return "该命令还没有运行记录";
  }
  const parts = [`运行 ${run.id}`];
  if (run.pid !== null) {
    parts.push(`PID ${run.pid}`);
  }
  if (run.exitCode !== null) {
    parts.push(`退出码 ${run.exitCode}`);
  }
  if (run.restartAttempt > 0) {
    parts.push(`重启次数 ${run.restartAttempt}`);
  }
  if (run.terminationReason !== null) {
    parts.push(run.terminationReason);
  }
  if (interactive.value) {
    parts.push("点击查看日志");
  }
  return parts.join(" · ");
});
</script>

<template>
  <component
    :is="interactive ? 'button' : 'span'"
    :class="badgeClass"
    :title="title"
    :type="interactive ? 'button' : undefined"
    :aria-label="interactive ? `查看运行日志（${label}）` : undefined"
    @click="interactive && emit('inspect')"
  >
    <span :class="dotClass" aria-hidden="true"></span>
    {{ label }}
  </component>
</template>
