<script setup lang="ts">
import { nextTick, onBeforeUnmount, ref, watch } from "vue";

/**
 * 跟随鼠标位置弹出的右键菜单。
 *
 * `MenuButton` 有自己的触发按钮可以锚定，右键菜单没有 —— 它出现在指针停下的
 * 地方，所以这里用 `position: fixed` 自己定位，并在贴近视口右/下边缘时朝反
 * 方向展开。菜单项沿用全局的 `.menu-item`，关闭时机也与 `MenuButton` 一致，
 * 额外多了滚动与窗口尺寸变化 —— 页面一动，菜单指向的位置就不再作数。
 */
const props = defineProps<{
  open: boolean;
  /** 视口坐标，通常来自 `contextmenu` 事件的 clientX / clientY。 */
  x: number;
  y: number;
  label: string;
}>();
const emit = defineEmits<{ close: [] }>();

/** 菜单与视口边缘之间至少留出的距离。 */
const VIEWPORT_MARGIN = 8;

const panel = ref<HTMLElement | null>(null);
const left = ref(0);
const top = ref(0);

/** 打开菜单前持有焦点的元素，键盘关闭时把焦点还回去。 */
let restoreTarget: HTMLElement | null = null;

function entries(): HTMLElement[] {
  // 只走顶层项。子菜单里的 menuitem 在折叠时仍在 DOM 里，整表扫进去
  // 方向键会跳进看不见的「打开方式」。
  return [
    ...(panel.value?.querySelectorAll<HTMLElement>(
      ":scope > [role='menuitem'], :scope > .menu-submenu > [role='menuitem']",
    ) ?? []),
  ];
}

/** 摆放菜单：边上放不下就翻到指针另一侧，翻过去仍放不下就贴边。 */
function place(): void {
  const element = panel.value;
  if (element === null) {
    return;
  }
  // 用布局尺寸而不是 `getBoundingClientRect`：入场那一帧菜单还带着缩放，
  // 量出来会比实际小一圈，翻转的判断也就跟着偏。
  const width = element.offsetWidth;
  const height = element.offsetHeight;
  const limitX = window.innerWidth - VIEWPORT_MARGIN;
  const limitY = window.innerHeight - VIEWPORT_MARGIN;
  const flippedX = props.x + width > limitX ? props.x - width : props.x;
  const flippedY = props.y + height > limitY ? props.y - height : props.y;
  left.value = Math.min(
    Math.max(flippedX, VIEWPORT_MARGIN),
    Math.max(limitX - width, VIEWPORT_MARGIN),
  );
  top.value = Math.min(
    Math.max(flippedY, VIEWPORT_MARGIN),
    Math.max(limitY - height, VIEWPORT_MARGIN),
  );
}

function dismiss(returnFocus: boolean): void {
  if (!props.open) {
    return;
  }
  if (returnFocus) {
    restoreTarget?.focus();
  }
  emit("close");
}

function onPointerDown(event: Event): void {
  if (panel.value?.contains(event.target as Node) !== true) {
    dismiss(false);
  }
}

function onScrollOrResize(): void {
  dismiss(false);
}

function onKeydown(event: KeyboardEvent): void {
  if (event.key === "Escape") {
    event.stopPropagation();
    dismiss(true);
    return;
  }
  if (event.key !== "ArrowDown" && event.key !== "ArrowUp") {
    return;
  }
  const items = entries();
  if (items.length === 0) {
    return;
  }
  event.preventDefault();
  const step = event.key === "ArrowDown" ? 1 : -1;
  const current = items.indexOf(document.activeElement as HTMLElement);
  const next =
    current === -1
      ? step === 1
        ? 0
        : items.length - 1
      : (current + step + items.length) % items.length;
  items[next]?.focus();
}

function attach(): void {
  document.addEventListener("pointerdown", onPointerDown, true);
  document.addEventListener("keydown", onKeydown, true);
  // 捕获阶段监听：内层滚动容器的 scroll 不冒泡到 window。
  window.addEventListener("scroll", onScrollOrResize, true);
  window.addEventListener("resize", onScrollOrResize);
}

function detach(): void {
  document.removeEventListener("pointerdown", onPointerDown, true);
  document.removeEventListener("keydown", onKeydown, true);
  window.removeEventListener("scroll", onScrollOrResize, true);
  window.removeEventListener("resize", onScrollOrResize);
}

// 坐标也一起看着：菜单开着时在另一处右击，`open` 在同一批更新里 true → false
// → true，只盯 `open` 的话这一轮什么都不会触发，菜单会留在上一个位置。
watch(
  () => [props.open, props.x, props.y] as const,
  async ([open]) => {
    if (!open) {
      restoreTarget = null;
      detach();
      return;
    }
    restoreTarget = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    left.value = props.x;
    top.value = props.y;
    attach();
    await nextTick();
    place();
    entries()[0]?.focus();
  },
  { immediate: true },
);

onBeforeUnmount(detach);
</script>

<template>
  <Transition name="context-menu">
    <!-- 选中任何一项都关闭菜单，各菜单项自己不必再记得关。 -->
    <div
      v-if="open"
      ref="panel"
      class="context-menu"
      role="menu"
      :aria-label="label"
      :style="{ left: `${left}px`, top: `${top}px` }"
      @click="dismiss(false)"
      @contextmenu.prevent
    >
      <slot />
    </div>
  </Transition>
</template>

<style scoped>
.context-menu {
  position: fixed;
  z-index: 40;
  display: grid;
  min-width: 132px;
  padding: var(--space-1);
  border: none;
  border-radius: var(--radius-md);
  background: var(--surface-raised);
  box-shadow: var(--shadow-md);
  /* 入场时贴着指针那一角长开，而不是从自己的中心撑出来。 */
  transform-origin: top left;
}

/* 菜单就落在指针下面，没有距离可走，只留一点点缩放交代它是被递出来的。 */
.context-menu-enter-active {
  transition:
    opacity var(--duration-1) var(--ease-out),
    transform var(--duration-1) var(--ease-out);
}

.context-menu-leave-active {
  transition: opacity var(--duration-1) var(--ease-in);
}

.context-menu-enter-from,
.context-menu-leave-to {
  opacity: 0;
}

.context-menu-enter-from {
  transform: scale(0.96);
}
</style>
