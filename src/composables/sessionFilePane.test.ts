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
    // Preference stays at what the operator chose; only display is clamped.
    expect(layout.userPreferredWidth.value).toBe(400);
    expect(window.localStorage.getItem("pc.files.width")).toBe("400");
  });

  it("signals collapse when budget drops below the minimum pane width", () => {
    const layout = useSessionFilePaneLayout();
    const available = TERMINAL_MIN_WIDTH + MONITOR_EXPANDED_WIDTH + (FILE_PANE_MIN_WIDTH - 20);
    expect(layout.applyWidthBudget(available, true)).toBe(true);
    expect(layout.width.value).toBe(FILE_PANE_DEFAULT_WIDTH);
    expect(layout.userPreferredWidth.value).toBe(FILE_PANE_DEFAULT_WIDTH);
  });

  it("clears the shared width budget only after the last pane unmounts", () => {
    const first = useSessionFilePaneLayout();
    const second = useSessionFilePaneLayout();
    first.resizeTo(400);
    first.retainWidthBudget();
    second.retainWidthBudget();
    first.applyWidthBudget(TERMINAL_MIN_WIDTH + MONITOR_EXPANDED_WIDTH + 200, true);
    expect(first.width.value).toBe(200);
    first.clearWidthBudget();
    // Sibling still holds the budget — display stays clamped.
    expect(second.width.value).toBe(200);
    second.clearWidthBudget();
    // Last pane gone — budget cleared, preferred width restored.
    expect(second.width.value).toBe(400);
  });

  it("restores the preferred width when the budget grows again", () => {
    const layout = useSessionFilePaneLayout();
    layout.resizeTo(400);
    const tight = TERMINAL_MIN_WIDTH + MONITOR_EXPANDED_WIDTH + 200;
    layout.applyWidthBudget(tight, true);
    expect(layout.width.value).toBe(200);
    const roomy = TERMINAL_MIN_WIDTH + MONITOR_EXPANDED_WIDTH + 500;
    expect(layout.applyWidthBudget(roomy, true)).toBe(false);
    expect(layout.width.value).toBe(400);
    expect(window.localStorage.getItem("pc.files.width")).toBe("400");
  });
});