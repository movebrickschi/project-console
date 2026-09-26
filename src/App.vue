<script setup lang="ts">
import { computed, onMounted, ref } from "vue";
import { RouterLink, RouterView, useRoute } from "vue-router";

import { prepareDesktopNotifications } from "./api/desktopNotification";
import AppIcon from "./components/AppIcon.vue";
import ToastStack from "./components/ToastStack.vue";
import WorkspaceTabBar from "./components/WorkspaceTabBar.vue";
import { useConnectionStore } from "./stores/connection";
import { useSettingsStore } from "./stores/settings";
import {
  SIDEBAR_MAX_WIDTH,
  SIDEBAR_MIN_WIDTH,
  useSidebarStore,
} from "./stores/sidebar";
import { useUiStore } from "./stores/ui";
import { filterKnownProgramIds } from "./api/localFile";
import { isDesktopHost } from "./api/client";
import {
  consumeEditorsMigrationDiscarded,
  listTextEditors,
  pruneUnresolvedProgramIds,
} from "./utils/sftpEditors";
import appIcon from "../assets/app-icon.svg?url";

const connection = useConnectionStore();
const settings = useSettingsStore();
const ui = useUiStore();
const sidebar = useSidebarStore();
const route = useRoute();

const workspaceRoute = computed(() => route.name === "console" || route.name === "ssh");

const navigation = [
  { name: "projects", label: "项目", hint: "登记与维护本地项目", icon: "projects" },
  { name: "runs", label: "运行", hint: "查看活动运行与日志", icon: "runs" },
  { name: "hosts", label: "主机", hint: "登记远程 SSH 主机", icon: "hosts" },
  { name: "console", label: "本地", hint: "打开本机 PowerShell", icon: "console" },
  { name: "ssh", label: "终端", hint: "远程终端与文件会话", icon: "terminal" },
  { name: "settings", label: "设置", hint: "主题、日志与诊断", icon: "settings" },
] as const;

/** One arrow key is a nudge; holding it down is how you cross the drawer. */
const RESIZE_STEP = 16;

const sidebarEl = ref<HTMLElement | null>(null);

const protocolLabel = computed(() => `协议 v${connection.status.protocolVersion ?? "-"}`);
const protocolShort = computed(() => `v${connection.status.protocolVersion ?? "-"}`);

/**
 * A click focuses what it hits, and the pointer that did the clicking is
 * already holding the drawer open; if that counted as focus the drawer would
 * stay out after every navigation. Only a keyboard arriving needs it opened.
 */
function onFocusIn(event: FocusEvent): void {
  const target = event.target;
  if (target instanceof Element && target.matches(":focus-visible")) {
    sidebar.focusEnter();
  }
}

function onFocusOut(event: FocusEvent): void {
  const next = event.relatedTarget;
  // Moving between the drawer's own controls is not leaving it.
  if (next instanceof Node && sidebarEl.value?.contains(next)) {
    return;
  }
  sidebar.focusLeave();
}

/** The width the drawer would have if the drag ended at this pointer. */
function widthAt(event: PointerEvent): number {
  const left = sidebarEl.value?.getBoundingClientRect().left ?? 0;
  return event.clientX - left;
}

function onResizeStart(event: PointerEvent): void {
  if (event.button !== 0) {
    return;
  }
  // Capture keeps the drag alive past the window edge and over the view, which
  // would otherwise swallow the moves as soon as the pointer left the handle.
  (event.currentTarget as Element).setPointerCapture(event.pointerId);
  sidebar.beginResize();
  // Stops the drag from selecting the text it sweeps across.
  event.preventDefault();
}

function onResizeMove(event: PointerEvent): void {
  if (!sidebar.resizing) {
    return;
  }
  sidebar.resizeTo(widthAt(event));
}

function onResizeEnd(event: PointerEvent): void {
  if (!sidebar.resizing) {
    return;
  }
  // The capture swallowed the `mouseleave` on the way out, so a drag that ended
  // past the edge would leave the drawer open until the pointer moved again.
  const endedOutside = widthAt(event) > sidebar.width;
  (event.currentTarget as Element).releasePointerCapture(event.pointerId);
  sidebar.endResize();
  if (endedOutside) {
    sidebar.pointerLeave();
  }
}

function onResizeKey(event: KeyboardEvent): void {
  switch (event.key) {
    case "ArrowLeft":
      sidebar.resizeBy(-RESIZE_STEP);
      break;
    case "ArrowRight":
      sidebar.resizeBy(RESIZE_STEP);
      break;
    case "Home":
      sidebar.resizeTo(SIDEBAR_MIN_WIDTH);
      break;
    case "End":
      sidebar.resizeTo(SIDEBAR_MAX_WIDTH);
      break;
    default:
      return;
  }
  event.preventDefault();
}

onMounted(async () => {
  ui.setThemePreference("system");
  void prepareDesktopNotifications();
  // Drop legacy absolute editor paths / invalid program ids once, then tip the operator.
  listTextEditors();
  let pruned = consumeEditorsMigrationDiscarded();
  if (isDesktopHost()) {
    const editors = listTextEditors();
    if (editors.length > 0) {
      try {
        const known = await filterKnownProgramIds(editors.map((item) => item.programId));
        pruned += pruneUnresolvedProgramIds(known);
      } catch {
        // Host probe failed; leave remembered editors for a later open attempt.
      }
    }
  }
  if (pruned > 0) {
    ui.notify("info", "请重新选择本地编辑器（安全更新）");
  }
  await connection.initialize();
  await settings.ensureLoaded();
});
</script>

<template>
  <div
    class="app"
    :class="{ 'app--resizing': sidebar.resizing }"
  >
    <aside
      ref="sidebarEl"
      class="sidebar"
      :class="{ 'sidebar--rail': sidebar.collapsed, 'sidebar--resizing': sidebar.resizing }"
      :style="{ width: `${sidebar.width}px` }"
      @mouseenter="sidebar.pointerEnter()"
      @mouseleave="sidebar.pointerLeave()"
      @focusin="onFocusIn"
      @focusout="onFocusOut"
    >
      <div class="brand" data-tauri-drag-region="deep">
        <img
          class="brand-mark"
          :src="appIcon"
          width="26"
          height="26"
          alt=""
          draggable="false"
          aria-hidden="true"
        />
        <div class="brand-text">
          <p class="brand-eyebrow">PROJECT CONSOLE</p>
          <strong>项目控制台</strong>
        </div>
      </div>

      <nav class="nav" aria-label="主导航">
        <RouterLink
          v-for="item in navigation"
          :key="item.name"
          class="nav-link"
          :to="{ name: item.name }"
          :title="item.hint"
        >
          <AppIcon :name="item.icon" />
          <span class="nav-label">{{ item.label }}</span>
        </RouterLink>
      </nav>

      <div class="sidebar-footer">
        <!-- What the rail hides here it hides with CSS: this is a live region,
             and the pointer now passes it often enough that adding and removing
             nodes would announce the same warning over and over. -->
        <p v-if="connection.status.incompatible" class="incompatible" role="alert">
          <span :class="{ 'visually-hidden': sidebar.collapsed }">
            守护进程协议版本不兼容，请更新应用或守护进程。
          </span>
          <span class="incompatible-mark" aria-hidden="true" title="守护进程协议版本不兼容">
            !
          </span>
        </p>
        <!-- 仅供参考，而轨道宽度容不下一整句；连接是否健康在设置页里还能看到。 -->
        <p v-else-if="connection.droppedEvents > 0" class="muted dropped">
          已丢弃 {{ connection.droppedEvents }} 条推送，界面已重新拉取快照。
        </p>
        <p class="muted version" :title="protocolLabel">
          {{ sidebar.collapsed ? protocolShort : protocolLabel }}
        </p>
      </div>

      <div
        class="resizer"
        role="separator"
        aria-orientation="vertical"
        aria-label="调整侧边栏宽度"
        :aria-valuenow="sidebar.expandedWidth"
        :aria-valuemin="SIDEBAR_MIN_WIDTH"
        :aria-valuemax="SIDEBAR_MAX_WIDTH"
        tabindex="0"
        @pointerdown="onResizeStart"
        @pointermove="onResizeMove"
        @pointerup="onResizeEnd"
        @pointercancel="onResizeEnd"
        @dblclick="sidebar.reset()"
        @keydown="onResizeKey"
      ></div>
    </aside>

    <div class="main">
      <WorkspaceTabBar />
      <main
        class="content"
        :class="{ 'scroll-y': !workspaceRoute, 'content--flush': workspaceRoute }"
      >
        <RouterView v-slot="{ Component, route: viewRoute }">
          <Transition name="view" mode="out-in">
            <component :is="Component" :key="viewRoute.path" />
          </Transition>
        </RouterView>
      </main>
    </div>

    <ToastStack />
  </div>
</template>

<style scoped>
.app {
  position: relative;
  display: flex;
  height: 100%;
}

/* While the edge is being dragged the pointer owns the whole window, so the
   cursor must not flicker back to a text caret over the view it sweeps. */
.app--resizing {
  cursor: col-resize;
  user-select: none;
}

/* In the flow: `.main` shrinks as the rail opens, instead of sitting under it.
   The drag handle is `position: absolute` on this box, so this stays relative. */
.sidebar {
  position: relative;
  z-index: 1;
  display: grid;
  flex: none;
  grid-template-rows: auto 1fr auto;
  gap: var(--space-4);
  min-height: 0;
  padding: 0 var(--space-4) var(--space-4);
  background: var(--surface-sunken);
  /* The rail and the open menu differ in more than width, and every one of
     those differences is on this one duration and curve. Anything left to
     switch instantly lands in the first frame, and the panel is then seen to
     jump once and glide afterwards — which is what reads as rough, not the
     length of the slide. Both directions are the same for the same reason:
     under a pointer the drawer is watched on the way out too. */
  transition:
    width var(--duration-2) var(--ease-out),
    padding var(--duration-2) var(--ease-out);
}

.sidebar--rail {
  padding: 0 var(--space-2) var(--space-4);
}

/* The width already follows the pointer; easing it as well makes it lag. */
.sidebar--resizing {
  transition: none;
}

.brand {
  display: flex;
  align-items: center;
  /* Taller than the 26px mark so the tile sits off the frameless window edge
     while still lining up with the workspace title bar. */
  height: calc(26px + var(--space-2) * 2);
  gap: var(--space-2);
  /* The wordmark keeps its own width while it fades, so without this it hangs
     past the closing edge for as long as the fade lasts. */
  overflow: hidden;
  transition:
    gap var(--duration-2) var(--ease-out),
    padding var(--duration-2) var(--ease-out);
}

/* Centring the mark with `justify-content` looked like the tidy way to do it
   and shook: the wordmark beside it narrows faster than the panel does, so
   free space opens mid-slide and centring eats it by pushing the mark right,
   only to pull it back once the panel catches up. Padding cannot do that —
   the mark travels from one offset to the other and never turns around.
   9px is what centres a 26px mark in the rail's 44px of content. */
.sidebar--rail .brand {
  gap: 0;
  padding-left: 9px;
}

.brand-mark {
  display: block;
  flex: none;
  width: 26px;
  height: 26px;
  /* The asset already has its own rounded tile; extra radius would clip it. */
  user-select: none;
}

/* Clipped away rather than taken out of the row: removing it would move the
   mark in a single step while the drawer around it is still gliding. */
.brand-text {
  min-width: 0;
  max-width: 100%;
  overflow: hidden;
  transition:
    max-width var(--duration-2) var(--ease-out),
    opacity var(--duration-1) var(--ease-out);
}

.sidebar--rail .brand-text {
  max-width: 0;
  opacity: 0;
}

/* At the narrowest width the wordmark would wrap under its own eyebrow. */
.brand-text > * {
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
}

.brand-eyebrow {
  color: var(--text-muted);
  font-size: 9px;
  font-weight: 700;
  letter-spacing: 0.14em;
}

.brand-text strong {
  display: block;
  color: var(--text-strong);
  font-size: 14px;
}

.nav {
  display: grid;
  align-content: start;
  gap: 2px;
}

.nav-link {
  position: relative;
  display: flex;
  align-items: center;
  gap: var(--space-2);
  /* This padding is also what centres the icon once the rail has clipped the
     name away: 12px either side of an 18px icon is the rail's 44px. It stays
     put at both widths so there is nothing here to switch mid-slide. */
  padding: var(--space-2) var(--space-3);
  border-radius: var(--radius-sm);
  color: var(--text-default);
  font-size: 13px;
  font-weight: 600;
  text-decoration: none;
  transition:
    background var(--transition),
    color var(--transition),
    gap var(--duration-2) var(--ease-out);
}

.nav-link:hover {
  background: var(--surface-hover);
  text-decoration: none;
}

.nav-link.router-link-active {
  color: var(--accent);
  background: var(--accent-soft);
}

/* The name is clipped away rather than removed, so it slides behind the closing
   edge with the drawer and stays available to a screen reader in the rail. */
.nav-label {
  max-width: 100%;
  overflow: hidden;
  white-space: nowrap;
  transition:
    max-width var(--duration-2) var(--ease-out),
    opacity var(--duration-1) var(--ease-out);
}

.sidebar--rail .nav-link {
  gap: 0;
}

.sidebar--rail .nav-label {
  max-width: 0;
  opacity: 0;
}

/* Left-aligned at both widths, and clipped rather than reflowed. Centring this
   for the rail was a lurch rather than a slide: the rule lands in the first
   frame of the close, while the panel behind it is still at full width, so the
   version threw itself into the middle of a 200px column and then rode the
   edge back. Anything that positions against the drawer's width has to be the
   width itself, not a rule that switches when the width starts moving. */
.sidebar-footer {
  display: grid;
  gap: var(--space-2);
  overflow: hidden;
  font-size: 11px;
}

.incompatible {
  padding: var(--space-2);
  border-radius: var(--radius-sm);
  color: var(--state-error);
  background: var(--state-error-soft);
  font-size: 11px;
  font-weight: 600;
}

/* In the rail only the marker shows, and it carries its own shape. */
.sidebar--rail .incompatible {
  padding: 0;
  background: transparent;
}

.incompatible-mark {
  display: none;
  place-items: center;
  width: 22px;
  height: 22px;
  border-radius: 50%;
  background: var(--state-error-soft);
  font-size: 12px;
  font-weight: 800;
}

.sidebar--rail .incompatible-mark {
  display: grid;
}

/* No room for a sentence, and this one is only advisory. */
.sidebar--rail .dropped {
  display: none;
}

.dropped,
.version {
  font-size: 11px;
}

/* At the rail's width this would wrap, and a second line here grows the footer
   and shoves the whole menu up mid-slide. */
.version {
  white-space: nowrap;
}

/* A hit area wide enough to grab, over a line that only shows when aimed at. */
.resizer {
  position: absolute;
  top: 0;
  right: -3px;
  bottom: 0;
  z-index: 3;
  width: 7px;
  cursor: col-resize;
  touch-action: none;
}

.resizer::after {
  content: "";
  position: absolute;
  top: 0;
  bottom: 0;
  left: 3px;
  width: 1px;
  background: var(--accent);
  opacity: 0;
  transition: opacity var(--transition);
}

.resizer:hover::after,
.sidebar--resizing .resizer::after {
  opacity: 1;
}

.main {
  display: grid;
  grid-template-rows: auto minmax(0, 1fr);
  flex: 1;
  min-width: 0;
  /* Without this the column grows to fit the page, `.content` never becomes
     shorter than what it holds, and a short window clips the view instead of
     scrolling it. */
  min-height: 0;
}

.content {
  min-width: 0;
  min-height: 0;
  padding: var(--space-4);
}

/* Terminal and file manager are the workspace itself: no page chrome around them. */
.content--flush {
  padding: 0;
  overflow: hidden;
}

/* Views rise into place and leave upward, so a navigation reads as moving
   forward through one surface instead of swapping two unrelated screens.

   `out-in` runs the two halves back to back rather than at once, so they share
   one budget instead of each taking a duration from the scale: navigation is
   something you do on the way to something else, and the whole swap has to stay
   under 200ms. That is also why the exit is trimmed below the shortest token —
   every millisecond it takes is one the next view has not started in. */
.view-enter-active {
  transition:
    opacity var(--duration-1) var(--ease-out),
    transform var(--duration-1) var(--ease-out);
}

.view-leave-active {
  transition:
    opacity 70ms var(--ease-in),
    transform 70ms var(--ease-in);
}

.view-enter-from {
  opacity: 0;
  transform: translateY(6px);
}

.view-leave-to {
  opacity: 0;
  transform: translateY(-3px);
}
</style>
