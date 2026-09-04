import { defineComponent } from "vue";
import { mount } from "@vue/test-utils";
import { beforeEach, describe, expect, it } from "vitest";

import {
  INSPECT_FRAME_DEFAULT_HEIGHT,
  INSPECT_FRAME_DEFAULT_WIDTH,
  INSPECT_FRAME_KEY,
  INSPECT_FRAME_MIN_HEIGHT,
  INSPECT_FRAME_MIN_WIDTH,
  INSPECT_PROC_WIDTHS_KEY,
  PROC_WIDTH_DEFAULTS,
  useInspectDialogFrame,
  useInspectProcWidths,
} from "./inspectDialogLayout";

function setViewport(width: number, height: number): void {
  Object.defineProperty(window, "innerWidth", { configurable: true, value: width });
  Object.defineProperty(window, "innerHeight", { configurable: true, value: height });
}

function mountFrame() {
  let api!: ReturnType<typeof useInspectDialogFrame>;
  mount(
    defineComponent({
      setup() {
        api = useInspectDialogFrame();
        api.place();
        return () => null;
      },
    }),
  );
  return api;
}

function mountProcCols() {
  let api!: ReturnType<typeof useInspectProcWidths>;
  mount(
    defineComponent({
      setup() {
        api = useInspectProcWidths();
        return () => null;
      },
    }),
  );
  return api;
}

describe("useInspectDialogFrame", () => {
  beforeEach(() => {
    window.localStorage.clear();
    setViewport(1600, 1000);
  });

  it("opens at the default size, centered", () => {
    const frame = mountFrame();
    expect(frame.width.value).toBe(INSPECT_FRAME_DEFAULT_WIDTH);
    expect(frame.height.value).toBe(INSPECT_FRAME_DEFAULT_HEIGHT);
    expect(frame.left.value).toBe(Math.round((1600 - INSPECT_FRAME_DEFAULT_WIDTH) / 2));
    expect(frame.top.value).toBe(Math.round((1000 - INSPECT_FRAME_DEFAULT_HEIGHT) / 2));
  });

  it("restores a remembered size and recenters", () => {
    window.localStorage.setItem(INSPECT_FRAME_KEY, JSON.stringify({ width: 900, height: 500 }));
    const frame = mountFrame();
    expect(frame.width.value).toBe(900);
    expect(frame.height.value).toBe(500);
    expect(frame.left.value).toBe(Math.round((1600 - 900) / 2));
  });

  it("grows from the south-east corner and remembers the size", () => {
    const frame = mountFrame();
    const left = frame.left.value;
    const top = frame.top.value;
    frame.beginResize("se", 1000, 800);
    frame.moveResize(1120, 860);
    expect(frame.width.value).toBe(INSPECT_FRAME_DEFAULT_WIDTH + 120);
    expect(frame.height.value).toBe(INSPECT_FRAME_DEFAULT_HEIGHT + 60);
    expect(frame.left.value).toBe(left);
    expect(frame.top.value).toBe(top);
    frame.endResize();
    expect(JSON.parse(window.localStorage.getItem(INSPECT_FRAME_KEY) ?? "{}")).toEqual({
      width: INSPECT_FRAME_DEFAULT_WIDTH + 120,
      height: INSPECT_FRAME_DEFAULT_HEIGHT + 60,
    });
  });

  it("keeps the right edge fixed when dragged from the west", () => {
    const frame = mountFrame();
    const right = frame.left.value + frame.width.value;
    frame.beginResize("w", frame.left.value, 400);
    frame.moveResize(frame.left.value - 80, 400);
    expect(frame.width.value).toBe(INSPECT_FRAME_DEFAULT_WIDTH + 80);
    expect(frame.left.value + frame.width.value).toBe(right);
  });

  it("clamps a drag below the minimum size", () => {
    const frame = mountFrame();
    frame.beginResize("se", 1000, 800);
    frame.moveResize(-4000, -4000);
    expect(frame.width.value).toBe(INSPECT_FRAME_MIN_WIDTH);
    expect(frame.height.value).toBe(INSPECT_FRAME_MIN_HEIGHT);
  });

  it("resets to the default size", () => {
    const frame = mountFrame();
    frame.beginResize("se", 1000, 800);
    frame.moveResize(1300, 900);
    frame.endResize();
    frame.reset();
    expect(frame.width.value).toBe(INSPECT_FRAME_DEFAULT_WIDTH);
    expect(frame.height.value).toBe(INSPECT_FRAME_DEFAULT_HEIGHT);
  });
});

describe("useInspectProcWidths", () => {
  beforeEach(() => {
    window.localStorage.clear();
  });

  it("starts at the defaults and remembers a dragged column", () => {
    const cols = mountProcCols();
    expect(cols.widths.value.name).toBe(PROC_WIDTH_DEFAULTS.name);
    cols.beginResize("name", 200);
    cols.moveResize(320);
    expect(cols.widths.value.name).toBe(PROC_WIDTH_DEFAULTS.name + 120);
    cols.endResize();
    expect(JSON.parse(window.localStorage.getItem(INSPECT_PROC_WIDTHS_KEY) ?? "{}").name).toBe(
      PROC_WIDTH_DEFAULTS.name + 120,
    );
  });

  it("restores a remembered column width", () => {
    window.localStorage.setItem(INSPECT_PROC_WIDTHS_KEY, JSON.stringify({ name: 360 }));
    const cols = mountProcCols();
    expect(cols.widths.value.name).toBe(360);
    expect(cols.widths.value.command).toBe(PROC_WIDTH_DEFAULTS.command);
  });

  it("resets one column to its default", () => {
    const cols = mountProcCols();
    cols.beginResize("command", 100);
    cols.moveResize(300);
    cols.endResize();
    cols.reset("command");
    expect(cols.widths.value.command).toBe(PROC_WIDTH_DEFAULTS.command);
  });
});
