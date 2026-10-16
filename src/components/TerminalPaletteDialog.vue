<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { useDialogFocus } from "../composables/dialogFocus";

import { useTerminalPaletteStore } from "../stores/terminalPalette";
import { useUiStore } from "../stores/ui";
import {
  ANSI_COLOR_FIELDS,
  CHROME_COLOR_FIELDS,
  namedPalette,
  previewSwatches,
  resolvePalette,
  TERMINAL_SCHEME_OPTIONS,
  type TerminalPalette,
  type TerminalPaletteScope,
  type TerminalSchemeId,
} from "../utils/terminalPalette";

const props = defineProps<{ open: boolean; scope: TerminalPaletteScope }>();
const emit = defineEmits<{ close: [] }>();

const palettes = useTerminalPaletteStore();
const ui = useUiStore();
const settings = computed(() => palettes.settingsOf(props.scope));

function cssVar(name: string): string {
  return getComputedStyle(document.documentElement).getPropertyValue(name).trim();
}

const heading = computed(() => (props.scope === "local" ? "本地控制台配色" : "SSH 终端配色"));
const lead = computed(() =>
  props.scope === "local"
    ? "作用于侧栏「本地」控制台。SSH 终端的配色单独设置，互不影响。选一套方案立刻改默认文字、背景和光标；没有颜色码的日志可用方案里的 16 色区分字段。"
    : "作用于这页的 SSH 终端。本地控制台的配色单独设置，互不影响。选一套方案立刻改默认文字、背景和光标；tail 出来的日志默认没有颜色码，打开「日志着色」后会用方案里的颜色区分时间、级别和字段。",
);

const current = computed(() =>
  resolvePalette(settings.value, {
    cssVar,
    appTheme: ui.resolvedTheme,
  }),
);

function swatchesFor(id: TerminalSchemeId): string[] {
  return previewSwatches(paletteFor(id));
}

function paletteFor(id: TerminalSchemeId): TerminalPalette {
  if (id === "custom") {
    return settings.value.custom ?? current.value;
  }
  if (id === "app") {
    return resolvePalette(
      { scheme: "app", custom: null },
      { cssVar, appTheme: ui.resolvedTheme },
    );
  }
  return namedPalette(id);
}

function selectScheme(id: TerminalSchemeId): void {
  if (id === "custom") {
    palettes.editAsCustom(props.scope, settings.value.custom ?? current.value);
    return;
  }
  palettes.applyScheme(props.scope, id);
}

function onColorInput(key: keyof TerminalPalette, event: Event): void {
  const target = event.target;
  if (!(target instanceof HTMLInputElement) || target.value === "") {
    return;
  }
  const value = target.value.toUpperCase();
  if (settings.value.scheme !== "custom" || settings.value.custom === null) {
    palettes.editAsCustom(props.scope, { ...current.value, [key]: value });
    return;
  }
  palettes.updateCustom(props.scope, key, value);
}

function schemeVisible(id: TerminalSchemeId): boolean {
  return id !== "custom" || settings.value.custom !== null || settings.value.scheme === "custom";
}

function onKeydown(event: KeyboardEvent): void {
  if (!props.open || event.key !== "Escape") {
    return;
  }
  event.preventDefault();
  event.stopPropagation();
  emit("close");
}

onMounted(() => document.addEventListener("keydown", onKeydown, true));
onBeforeUnmount(() => document.removeEventListener("keydown", onKeydown, true));

const focusRoot = ref<HTMLElement | null>(null);
// Move focus in on open, keep Tab inside, and hand focus back on close, so
// keys stop reaching the terminal underneath.
useDialogFocus({ isOpen: () => props.open, root: focusRoot });
</script>

<template>
  <Transition name="dialog">
    <div v-if="open" class="overlay" @click.self="emit('close')">
      <div ref="focusRoot" class="dialog card" role="dialog" aria-modal="true" aria-labelledby="terminal-palette-title">
        <h2 id="terminal-palette-title">{{ heading }}</h2>
        <p class="muted dialog-lead">{{ lead }}</p>

        <div
          class="preview"
          :style="{ backgroundColor: current.background, color: current.foreground }"
        >
          <p class="preview-line">Welcome to Ubuntu 22.04.4 LTS</p>
          <p class="preview-line">
            <span :style="{ color: current.cyan }">Documentation:</span>
            <span :style="{ color: current.brightCyan }"> https://help.ubuntu.com</span>
          </p>
          <p class="preview-line">
            System load:
            <span :style="{ color: current.brightGreen }"> 0.0</span>
            {{ "  " }}IPv4 address for eth0:
            <span :style="{ color: current.brightBlue }"> 172.16.0.175</span>
          </p>
          <p class="preview-line">
            <span :style="{ color: current.yellow }">apt list --upgradable</span>
            {{ "  " }}
            <span :style="{ color: current.brightRed }">*** System restart required ***</span>
          </p>
          <p class="preview-line">
            <span :style="{ color: current.cyan }">2026-09-04 14:47:51.034</span>
            {{ " " }}
            <span :style="{ color: current.brightBlack }">[http-nio-8023-exec-7]</span>
            {{ " " }}
            <span :style="{ color: current.brightGreen }">INFO</span>
            {{ " " }}
            <span :style="{ color: current.magenta }">GET</span>
            {{ " " }}
            <span :style="{ color: current.cyan }">/api/app/expert/agents</span>
            {{ " " }}
            <span :style="{ color: current.blue }">status</span>
            <span :style="{ color: current.brightBlack }">=</span>
            <span :style="{ color: current.brightGreen }">200</span>
          </p>
          <div class="preview-swatches" aria-hidden="true">
            <span
              v-for="(color, index) in previewSwatches(current)"
              :key="index"
              class="dot"
              :style="{ backgroundColor: color }"
            ></span>
          </div>
        </div>

        <div class="dialog-body">
          <fieldset class="schemes">
            <legend>方案</legend>
            <div class="scheme-grid">
              <button
                v-for="option in TERMINAL_SCHEME_OPTIONS.filter((item) => schemeVisible(item.id))"
                :key="option.id"
                type="button"
                class="scheme"
                :class="{ 'scheme--active': settings.scheme === option.id }"
                :aria-pressed="settings.scheme === option.id"
                @click="selectScheme(option.id)"
              >
                <span class="scheme-dots" aria-hidden="true">
                  <span
                    v-for="(color, index) in swatchesFor(option.id)"
                    :key="index"
                    class="dot"
                    :style="{ backgroundColor: color }"
                  ></span>
                </span>
                <span class="scheme-copy">
                  <span class="scheme-label">{{ option.label }}</span>
                  <span class="scheme-hint">{{ option.hint }}</span>
                </span>
              </button>
            </div>
          </fieldset>

          <fieldset class="schemes">
            <legend>日志</legend>
            <label class="checkbox">
              <input
                type="checkbox"
                :checked="settings.colorizeLogs !== false"
                @change="
                  palettes.setColorizeLogs(scope, ($event.target as HTMLInputElement).checked)
                "
              />
              日志着色
            </label>
            <p class="field-hint">
              tail、Java / 结构化日志没有颜色码时，用当前方案给时间、级别、JSON 字段上色。ls、vim
              等已经自带 ANSI 的输出不受影响。
            </p>
          </fieldset>
        </div>

        <details class="colours">
          <summary>微调颜色</summary>
          <div class="colour-grid">
            <label v-for="field in CHROME_COLOR_FIELDS" :key="field.key" class="colour">
              <input
                :value="current[field.key].toLowerCase()"
                type="color"
                :aria-label="field.label"
                @input="onColorInput(field.key, $event)"
              />
              <span>{{ field.label }}</span>
            </label>
          </div>
          <div class="colour-grid colour-grid--ansi">
            <label v-for="field in ANSI_COLOR_FIELDS" :key="field.key" class="colour">
              <input
                :value="current[field.key].toLowerCase()"
                type="color"
                :aria-label="field.label"
                @input="onColorInput(field.key, $event)"
              />
              <span>{{ field.label }}</span>
            </label>
          </div>
        </details>

        <div class="dialog-actions">
          <button type="button" class="button" @click="palettes.reset(scope)">恢复默认</button>
          <span class="spacer"></span>
          <button type="button" class="button button--primary" @click="emit('close')">关闭</button>
        </div>
      </div>
    </div>
  </Transition>
</template>

<style scoped>
.overlay {
  position: fixed;
  inset: 0;
  z-index: 50;
  display: grid;
  place-items: center;
  padding: var(--space-4);
  background: var(--overlay);
}

.dialog {
  display: grid;
  grid-template-rows: auto auto auto minmax(0, 1fr) auto auto;
  gap: var(--space-3);
  width: min(560px, 100%);
  max-height: calc(100vh - 64px);
  overflow: hidden;
  padding: var(--space-4);
  box-shadow: var(--shadow-lg);
}

.dialog-body {
  display: grid;
  gap: var(--space-3);
  min-height: 0;
  overflow-y: auto;
  overflow-anchor: none;
}

.dialog-lead {
  font-size: 13px;
}

.preview {
  display: grid;
  gap: 2px;
  padding: var(--space-3);
  border-radius: var(--radius-sm);
  font-family: var(--font-mono);
  font-size: 12px;
  line-height: 1.45;
}

.preview-line {
  margin: 0;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.preview-swatches,
.scheme-dots {
  display: flex;
  gap: 4px;
}

.preview-swatches {
  margin-top: var(--space-2);
}

.dot {
  width: 10px;
  height: 10px;
  border-radius: 50%;
  box-shadow: inset 0 0 0 1px rgba(255, 255, 255, 0.18);
}

.schemes {
  display: grid;
  gap: var(--space-2);
  min-height: 0;
  margin: 0;
  padding: 0;
  border: none;
}

.schemes legend,
.colours summary {
  padding: 0;
  color: var(--text-muted);
  font-size: 12px;
  font-weight: 650;
  letter-spacing: 0.02em;
}

.colours {
  margin: 0;
}

.colours summary {
  cursor: pointer;
  user-select: none;
}

.colours[open] {
  display: grid;
  gap: var(--space-2);
}

.scheme-grid {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: var(--space-2);
}

.scheme {
  display: grid;
  gap: var(--space-1);
  padding: var(--space-2);
  border: 1px solid transparent;
  border-radius: var(--radius-sm);
  background: var(--surface-control);
  text-align: left;
  cursor: pointer;
  overflow-anchor: none;
  transition:
    border-color var(--transition),
    background var(--transition);
}

.scheme:hover {
  background: var(--surface-hover);
}

.scheme--active {
  border-color: var(--accent);
  box-shadow: inset 0 0 0 1px var(--accent);
}

.scheme-copy {
  display: grid;
  gap: 1px;
}

.scheme-label {
  font-size: 12px;
  font-weight: 650;
  color: var(--text-default);
}

.scheme-hint {
  font-size: 11px;
  color: var(--text-muted);
}

.colour-grid {
  display: grid;
  grid-template-columns: repeat(5, minmax(0, 1fr));
  gap: var(--space-2);
}

.colour-grid--ansi {
  grid-template-columns: repeat(4, minmax(0, 1fr));
  margin-top: var(--space-2);
}

.colour {
  display: grid;
  justify-items: center;
  gap: 4px;
  font-size: 11px;
  color: var(--text-muted);
}

.colour span {
  white-space: nowrap;
}

.colour input[type="color"] {
  width: 28px;
  height: 22px;
  padding: 0;
  border: 1px solid var(--line-soft);
  border-radius: 4px;
  background: transparent;
  cursor: pointer;
}

.dialog-actions {
  display: flex;
  align-items: center;
  gap: var(--space-2);
  padding-top: var(--space-3);
}

@media (max-width: 520px) {
  .scheme-grid {
    grid-template-columns: 1fr;
  }

  .colour-grid,
  .colour-grid--ansi {
    grid-template-columns: repeat(4, minmax(0, 1fr));
  }
}
</style>
