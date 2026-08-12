import { createPinia, setActivePinia } from "pinia";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  SIDEBAR_DEFAULT_WIDTH,
  SIDEBAR_HOVER_DELAY,
  SIDEBAR_MAX_WIDTH,
  SIDEBAR_MIN_WIDTH,
  SIDEBAR_RAIL_WIDTH,
  useSidebarStore,
} from "./sidebar";

/** A store reading storage as it would on a fresh launch. */
function launch() {
  setActivePinia(createPinia());
  return useSidebarStore();
}

describe("sidebar store", () => {
  beforeEach(() => {
    window.localStorage.clear();
    vi.useFakeTimers();
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  it("rests as a rail and opens under a pointer that stays", () => {
    const sidebar = launch();
    expect(sidebar.collapsed).toBe(true);
    expect(sidebar.width).toBe(SIDEBAR_RAIL_WIDTH);

    sidebar.pointerEnter();
    vi.advanceTimersByTime(SIDEBAR_HOVER_DELAY);
    expect(sidebar.width).toBe(SIDEBAR_DEFAULT_WIDTH);

    sidebar.pointerLeave();
    expect(sidebar.collapsed).toBe(true);
  });

  it("ignores a pointer that is only passing over the rail", () => {
    const sidebar = launch();

    sidebar.pointerEnter();
    vi.advanceTimersByTime(SIDEBAR_HOVER_DELAY - 1);
    sidebar.pointerLeave();

    // The drawer throws itself over the view, so the pointer has to mean it.
    vi.advanceTimersByTime(SIDEBAR_HOVER_DELAY);
    expect(sidebar.collapsed).toBe(true);
  });

  it("opens for a keyboard, which has no pointer to hover with", () => {
    const sidebar = launch();

    sidebar.focusEnter();
    expect(sidebar.collapsed).toBe(false);

    // The pointer leaving is not the keyboard leaving.
    sidebar.pointerLeave();
    expect(sidebar.collapsed).toBe(false);

    sidebar.focusLeave();
    expect(sidebar.collapsed).toBe(true);
  });

  it("stays open for a drag that has pulled the pointer past its edge", () => {
    const sidebar = launch();
    sidebar.beginResize();

    expect(sidebar.collapsed).toBe(false);
    sidebar.resizeTo(320);
    expect(sidebar.width).toBe(320);

    sidebar.endResize();
    expect(sidebar.collapsed).toBe(true);
  });

  it("keeps a width the user asked for inside a usable range", () => {
    const sidebar = launch();

    sidebar.resizeTo(9_000);
    expect(sidebar.expandedWidth).toBe(SIDEBAR_MAX_WIDTH);

    sidebar.resizeTo(10);
    expect(sidebar.expandedWidth).toBe(SIDEBAR_MIN_WIDTH);

    sidebar.resizeBy(16);
    expect(sidebar.expandedWidth).toBe(SIDEBAR_MIN_WIDTH + 16);

    sidebar.reset();
    expect(sidebar.expandedWidth).toBe(SIDEBAR_DEFAULT_WIDTH);
  });

  it("remembers the width for the next launch", () => {
    const first = launch();
    first.resizeTo(288);

    const second = launch();
    expect(second.expandedWidth).toBe(288);
    // Nothing latches the drawer open, so a launch always starts at the rail.
    expect(second.collapsed).toBe(true);
  });

  it("writes once when a drag ends rather than on every pointer move", () => {
    const sidebar = launch();

    sidebar.beginResize();
    sidebar.resizeTo(260);
    expect(window.localStorage.getItem("console.sidebar.width")).toBe(null);

    sidebar.endResize();
    expect(window.localStorage.getItem("console.sidebar.width")).toBe("260");
  });
});
