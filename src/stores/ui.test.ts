import { createPinia, setActivePinia } from "pinia";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { useUiStore } from "./ui";

describe("ui store toasts", () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    vi.useFakeTimers();
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  it("dismisses success, info, and error toasts after the same timeout", () => {
    const ui = useUiStore();
    ui.notify("success", "ok");
    ui.notify("info", "note");
    ui.notify("error", "fail");
    expect(ui.toasts).toHaveLength(3);

    vi.advanceTimersByTime(2_999);
    expect(ui.toasts).toHaveLength(3);

    vi.advanceTimersByTime(1);
    expect(ui.toasts).toHaveLength(0);
  });
});

describe("ui store theme", () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    document.documentElement.dataset["theme"] = "";
    document.documentElement.style.colorScheme = "";
  });

  it("applies data-theme and color-scheme so native selects follow dark UI", () => {
    const ui = useUiStore();
    ui.setThemePreference("dark");
    expect(ui.resolvedTheme).toBe("dark");
    expect(document.documentElement.dataset["theme"]).toBe("dark");
    expect(document.documentElement.style.colorScheme).toBe("dark");

    ui.setThemePreference("light");
    expect(ui.resolvedTheme).toBe("light");
    expect(document.documentElement.dataset["theme"]).toBe("light");
    expect(document.documentElement.style.colorScheme).toBe("light");
  });
});
