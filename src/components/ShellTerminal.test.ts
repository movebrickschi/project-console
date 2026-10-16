import { flushPromises, mount } from "@vue/test-utils";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type {
  AttachShellSessionParams,
  ResizeShellSessionParams,
  ShellSessionInfo,
} from "../api/generated";
import { useConnectionStore } from "../stores/connection";
import { installFakeHost, sampleShellSession } from "../test/harness";
import { bytesToBase64 } from "../utils/base64";
import ShellTerminal from "./ShellTerminal.vue";

const written = vi.hoisted(() => ({ text: "" }));

vi.mock("@xterm/xterm", () => {
  const disposable = { dispose: () => undefined };
  class Terminal {
    options: Record<string, unknown> = {};
    rows = 30;
    cols = 120;
    element: HTMLElement | null = null;
    textarea: HTMLTextAreaElement | null = null;
    constructor() {
      return new Proxy(this, {
        get(target, prop, receiver) {
          if (prop in target) {
            return Reflect.get(target, prop, receiver);
          }
          return () => disposable;
        },
      });
    }
    open(host: HTMLElement): void {
      this.element = host;
    }
    write(data: string | Uint8Array): void {
      written.text += typeof data === "string" ? data : new TextDecoder().decode(data);
    }
    loadAddon(): void {}
    focus(): void {}
    refresh(): void {}
    dispose(): void {}
  }
  return { Terminal };
});

vi.mock("@xterm/addon-fit", () => ({
  FitAddon: class {
    activate(): void {}
    fit(): void {}
    dispose(): void {}
  },
}));

vi.mock("@xterm/addon-search", () => ({
  SearchAddon: class {
    activate(): void {}
    dispose(): void {}
    findNext(): boolean {
      return false;
    }
    findPrevious(): boolean {
      return false;
    }
    clearDecorations(): void {}
    onDidChangeResults(): { dispose: () => void } {
      return { dispose: () => undefined };
    }
  },
}));

const encoder = new TextEncoder();

function page(session: ShellSessionInfo, texts: string[]) {
  return {
    session,
    chunks: texts.map((text, index) => ({
      sessionId: session.id,
      seq: index + 1,
      dataBase64: bytesToBase64(encoder.encode(text)),
    })),
    firstAvailableSeq: texts.length > 0 ? 1 : null,
    more: false,
  };
}

function mountTerminal(session: ShellSessionInfo) {
  return mount(ShellTerminal, { props: { session, active: true }, attachTo: document.body });
}

describe("ShellTerminal", () => {
  beforeEach(() => {
    written.text = "";
    window.localStorage.clear();
    if (typeof window.ResizeObserver !== "function") {
      Object.defineProperty(window, "ResizeObserver", {
        configurable: true,
        writable: true,
        value: class {
          observe(): void {}
          disconnect(): void {}
        },
      });
    }
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  it("shows the replayed scrollback, not the startup overlay, when switching back", async () => {
    // A full-screen program (e.g. a TUI) may leave only cursor/clear sequences
    // in the retained tail; the overlay used to wait for visible text forever.
    const session = sampleShellSession({ title: "goofish", lastSeq: 2 });
    installFakeHost({
      "shell.attach": () => page(session, ["\u001b[?1049h", "\u001b[2J\u001b[H"]),
    });

    const wrapper = mountTerminal(session);
    await flushPromises();

    expect(wrapper.find(".startup-overlay").exists()).toBe(false);
    expect(wrapper.text()).not.toContain("正在启动");
    expect(written.text).toContain("\u001b[2J");
    wrapper.unmount();
  });

  it("keeps the overlay for a fresh launch until visible output arrives", async () => {
    const session = sampleShellSession({ lastSeq: 0 });
    const host = installFakeHost({
      "shell.attach": () => page(session, []),
      "events.subscribe": () => ({ subscriptionId: "sub-1" }),
    });
    await useConnectionStore().initialize();

    const wrapper = mountTerminal(session);
    await flushPromises();
    expect(wrapper.find(".startup-overlay").exists()).toBe(true);

    host.emitEvent({
      type: "shell.data",
      payload: {
        chunk: { sessionId: session.id, seq: 1, dataBase64: bytesToBase64(encoder.encode("PS C:\\>")) },
      },
    } as never);
    await flushPromises();

    expect(written.text).toContain("PS C:\\>");
    expect(wrapper.find(".startup-overlay").exists()).toBe(false);
    wrapper.unmount();
  });

  it("drops the overlay after a timeout and offers 连接 when still connecting", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    const session = sampleShellSession({ state: "connecting", lastSeq: 0 });
    installFakeHost({ "shell.attach": () => page(session, []) });

    const wrapper = mountTerminal(session);
    await flushPromises();
    expect(wrapper.find(".startup-overlay").exists()).toBe(true);

    vi.advanceTimersByTime(10_000);
    await flushPromises();

    expect(wrapper.find(".startup-overlay").exists()).toBe(false);
    expect(wrapper.text()).toContain("启动超时");
    const reconnect = wrapper.findAll("button").find((button) => button.text() === "连接");
    expect(reconnect).toBeDefined();
    await reconnect?.trigger("click");
    expect(wrapper.emitted("reconnect")).toHaveLength(1);
    wrapper.unmount();
  });

  it("surfaces a failed replay and retries it", async () => {
    const session = sampleShellSession({ title: "goofish", lastSeq: 1 });
    const attaches: AttachShellSessionParams[] = [];
    const host = installFakeHost({
      "shell.attach": (params: AttachShellSessionParams) => {
        attaches.push(params);
        throw { code: -32603, message: "request timed out" };
      },
    });

    const wrapper = mountTerminal(session);
    await flushPromises();

    expect(wrapper.text()).toContain("终端输出同步失败：request timed out");
    expect(wrapper.find(".startup-overlay").exists()).toBe(false);

    host.setHandlers({
      "shell.attach": (params: AttachShellSessionParams) => {
        attaches.push(params);
        return page(session, ["hello from goofish"]);
      },
    });
    const retry = wrapper.findAll("button").find((button) => button.text() === "重试");
    expect(retry).toBeDefined();
    await retry?.trigger("click");
    await flushPromises();

    expect(attaches).toHaveLength(2);
    expect(attaches[1]?.afterSeq).toBeNull();
    expect(written.text).toContain("hello from goofish");
    expect(wrapper.text()).not.toContain("终端输出同步失败");
    wrapper.unmount();
  });

  it("asks a re-attached full-screen program to repaint once the replay lands", async () => {
    // Replaying only the retained tail of a TUI leaves a black screen; a PTY
    // size change makes ConPTY / the program redraw everything.
    const width = vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockReturnValue(800);
    const height = vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(600);
    const session = sampleShellSession({ title: "goofish", lastSeq: 2 });
    const resizes: ResizeShellSessionParams[] = [];
    installFakeHost({
      "shell.attach": () => page(session, ["\u001b[?1049h", "\u001b[5;10Hspinner"]),
      "shell.resize": (params: ResizeShellSessionParams) => {
        resizes.push(params);
        return { accepted: true };
      },
    });

    const wrapper = mountTerminal(session);
    await flushPromises();
    await vi.waitFor(() => expect(resizes.length).toBeGreaterThanOrEqual(2));

    expect(resizes.slice(0, 2).map((params) => [params.cols, params.rows])).toEqual([
      [120, 29],
      [120, 30],
    ]);
    wrapper.unmount();
    width.mockRestore();
    height.mockRestore();
  });
});