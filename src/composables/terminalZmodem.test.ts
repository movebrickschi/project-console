import { flushPromises, mount } from "@vue/test-utils";
import { describe, expect, it } from "vitest";
import Zmodem from "zmodem.js/src/zmodem_browser";

import {
  useTerminalZmodem,
  zmodemProgressLabel,
  type TerminalZmodem,
} from "./terminalZmodem";

function zrinitBytes(): Uint8Array {
  const header = (
    Zmodem as unknown as {
      Header: { build: (name: string, flags?: string[]) => { to_hex: () => number[] } };
    }
  ).Header.build("ZRINIT", ["CANFDX", "CANOVIO"]);
  return Uint8Array.from(header.to_hex());
}

function headerBytes(name: string): Uint8Array {
  const header = (
    Zmodem as unknown as {
      Header: { build: (name: string, flags?: string[]) => { to_hex: () => number[] } };
    }
  ).Header.build(name);
  return Uint8Array.from(header.to_hex());
}

function mountZmodem(options: {
  pickFiles?: () => Promise<string[] | null>;
  pickSaveDirectory?: () => Promise<string | null>;
  desktop?: boolean;
}): {
  api: TerminalZmodem;
  written: Uint8Array[];
  notices: string[];
} {
  const written: Uint8Array[] = [];
  const notices: string[] = [];
  let api: TerminalZmodem | undefined;
  mount({
    setup() {
      api = useTerminalZmodem({
        send: async () => true,
        write: (bytes) => {
          written.push(bytes);
        },
        notify: (_kind, message) => {
          notices.push(message);
        },
        pickFiles: options.pickFiles ?? (async () => null),
        pickSaveDirectory: options.pickSaveDirectory ?? (async () => null),
        desktop: () => options.desktop !== false,
      });
      return api;
    },
    template: "<div />",
  });
  if (api === undefined) {
    throw new Error("expected zmodem api");
  }
  return { api, written, notices };
}

describe("zmodemProgressLabel", () => {
  it("names the direction and formats a known size", () => {
    expect(
      zmodemProgressLabel({
        direction: "receive",
        fileName: "notes.txt",
        transferredBytes: 1024,
        totalBytes: 2048,
        fileIndex: 1,
        fileCount: 1,
      }),
    ).toBe("ZMODEM 接收 · notes.txt · 1 KiB / 2 KiB");
  });
});

describe("useTerminalZmodem", () => {
  it("writes replay bytes to the terminal without opening a picker", async () => {
    let picked = false;
    const { api, written, notices } = mountZmodem({
      pickFiles: async () => {
        picked = true;
        return null;
      },
    });
    api.consume(new TextEncoder().encode("hello"), "replay");
    await flushPromises();
    expect(new TextDecoder().decode(written[0])).toBe("hello");
    expect(picked).toBe(false);
    expect(notices).toEqual([]);
    expect(api.handleInput("x")).toBe(true);
  });

  it("lets ordinary live text through to the terminal", async () => {
    const { api, written } = mountZmodem({});
    api.consume(new TextEncoder().encode("ls\r\n"), "live");
    await flushPromises();
    expect(written.some((chunk) => new TextDecoder().decode(chunk).includes("ls"))).toBe(true);
  });

  it("opens a file picker when the peer starts rz", async () => {
    let picked = 0;
    const { api } = mountZmodem({
      pickFiles: async () => {
        picked += 1;
        return null;
      },
    });
    api.consume(zrinitBytes(), "live");
    await flushPromises();
    expect(picked).toBe(1);
    api.dispose();
  });

  it("does not open a picker for a replayed rz handshake", async () => {
    let picked = 0;
    const { api } = mountZmodem({
      pickFiles: async () => {
        picked += 1;
        return null;
      },
    });
    api.consume(zrinitBytes(), "replay");
    await flushPromises();
    expect(picked).toBe(0);
  });

  it("shows the receive bar for sz and waits for an offer before asking where to save", async () => {
    let asked = 0;
    const { api } = mountZmodem({
      pickSaveDirectory: async () => {
        asked += 1;
        return null;
      },
    });
    api.consume(headerBytes("ZRQINIT"), "live");
    await flushPromises();
    expect(api.active.value).toBe(true);
    expect(api.progress.value?.direction).toBe("receive");
    expect(asked).toBe(0);
    api.dispose();
  });

  it("starts a fresh transfer after the operator cancelled the previous one", async () => {
    let picked = 0;
    const { api } = mountZmodem({
      pickFiles: async () => {
        picked += 1;
        return new Promise<string[] | null>(() => undefined);
      },
    });
    api.consume(zrinitBytes(), "live");
    await flushPromises();
    expect(picked).toBe(1);
    api.cancel();
    expect(api.active.value).toBe(false);
    api.consume(new TextEncoder().encode("\r\n"), "live");
    api.consume(zrinitBytes(), "live");
    await flushPromises();
    expect(picked).toBe(2);
    expect(api.active.value).toBe(true);
    api.dispose();
  });
});
