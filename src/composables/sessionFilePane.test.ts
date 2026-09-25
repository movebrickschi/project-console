import { beforeEach, describe, expect, it } from "vitest";

import {
  FILE_PANE_DEFAULT_WIDTH,
  FILE_PANE_MIN_WIDTH,
  MONITOR_EXPANDED_WIDTH,
  TERMINAL_MIN_WIDTH,
  resetSessionFilePaneLayout,
  useSessionFilePaneLayout,
} from "./sessionFilePane";

describe("sessionFilePane width budget", () => {
  beforeEach(() => {
    window.localStorage.clear();
    resetSessionFilePaneLayout();
  });

  it("shrinks the pane when the main area cannot fit terminal + monitor", () => {
    const layout = useSessionFilePaneLayout();
    layout.resizeTo(400);
    const available = TERMINAL_MIN_WIDTH + MONITOR_EXPANDED_WIDTH + 200;
    expect(layout.applyWidthBudget(available, true)).toBe(false);
    expect(layout.width.value).toBe(200);
  });

  it("signals collapse when budget drops below the minimum pane width", () => {
    const layout = useSessionFilePaneLayout();
    const available = TERMINAL_MIN_WIDTH + MONITOR_EXPANDED_WIDTH + (FILE_PANE_MIN_WIDTH - 20);
    expect(layout.applyWidthBudget(available, true)).toBe(true);
    expect(layout.width.value).toBe(FILE_PANE_DEFAULT_WIDTH);
  });
});
