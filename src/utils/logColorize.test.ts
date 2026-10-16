import { afterEach, describe, expect, it, vi } from "vitest";

import {
  colorizeLogLine,
  colorizeLogText,
  looksLikeLog,
  looksLikeLogPrefix,
  LogColorizeStream,
  paintLogText,
  tokenizeLogLine,
  tokensToAnsi,
} from "./logColorize";

const SAMPLE =
  "2026-09-04 14:47:51.034 [http-nio-8023-exec-7] INFO  com.hellome.interceptor.RequestLogFilter - GET /api/app/expert/agents";

const KV =
  "ts=2026-09-04 14:47:51.034\tlevel=INFO\tapp=hellome-server\tmethod=GET\turi=/api/app/expert/agents\tstatus=200\telapsedMs=12";

function encoded(text: string): Uint8Array {
  return new TextEncoder().encode(text);
}

describe("looksLikeLog", () => {
  it("accepts Java timestamps, key=value rows and JSON objects", () => {
    expect(looksLikeLog(SAMPLE)).toBe(true);
    expect(looksLikeLog(KV)).toBe(true);
    expect(looksLikeLog('{"level":"INFO","uri":"/health"}')).toBe(true);
  });

  it("leaves prompts and ordinary commands alone", () => {
    expect(looksLikeLog("[hzhy@host ~]$ ")).toBe(false);
    expect(looksLikeLog("tail -f hellome-server.log")).toBe(false);
    expect(looksLikeLog("cd /mnt/logs/hellome.sit.huizhi.com/")).toBe(false);
    expect(looksLikeLog("total 128")).toBe(false);
  });
});

describe("tokenizeLogLine", () => {
  it("colours a Java request line with the 16-colour indices", () => {
    const tokens = tokenizeLogLine(SAMPLE);
    expect(tokens).not.toBeNull();
    const joined = (tokens ?? []).map((token) => token.text).join("");
    expect(joined).toBe(SAMPLE);

    const byText = new Map((tokens ?? []).map((token) => [token.text, token]));
    expect(byText.get("2026-09-04 14:47:51.034")?.fg).toBe(6);
    expect(byText.get("[http-nio-8023-exec-7]")?.fg).toBe(8);
    expect(byText.get("INFO")?.fg).toBe(10);
    expect(byText.get("com.hellome.interceptor.RequestLogFilter")?.fg).toBe(4);
    expect(byText.get("GET")?.fg).toBe(5);
    expect(byText.get("/api/app/expert/agents")?.fg).toBe(6);
  });

  it("colours structured key=value fields including a spaced timestamp", () => {
    const tokens = tokenizeLogLine(KV);
    expect(tokens).not.toBeNull();
    const values = Object.fromEntries(
      (tokens ?? [])
        .map((token, index, list) => {
          if (token.text !== "=") {
            return null;
          }
          const key = list[index - 1]?.text;
          const value = list[index + 1];
          return key === undefined || value === undefined ? null : [key, value];
        })
        .filter((entry): entry is [string, { text: string; fg: number | null }] => entry !== null),
    );
    expect(values["ts"]?.text).toBe("2026-09-04 14:47:51.034");
    expect(values["ts"]?.fg).toBe(6);
    expect(values["level"]?.fg).toBe(10);
    expect(values["method"]?.fg).toBe(5);
    expect(values["status"]?.fg).toBe(10);
    expect(values["elapsedMs"]?.fg).toBe(3);
  });

  it("colours JSON keys and a level string inside a log object", () => {
    const tokens = tokenizeLogLine('{"level":"ERROR","elapsedMs":41}');
    expect(tokens).not.toBeNull();
    const texts = (tokens ?? []).map((token) => [token.text, token.fg]);
    expect(texts).toContainEqual(['"level"', 6]);
    expect(texts).toContainEqual(['"ERROR"', 9]);
    expect(texts).toContainEqual(["41", 3]);
  });

  it("colours JSON nested in a Java request line", () => {
    const line =
      '2026-09-04 14:47:51.034 [http-nio-8023-exec-7] INFO  com.hellome.Foo - {"code":0,"message":"ok"}';
    const tokens = tokenizeLogLine(line);
    expect(tokens).not.toBeNull();
    const texts = (tokens ?? []).map((token) => [token.text, token.fg]);
    expect(texts).toContainEqual(['"code"', 6]);
    expect(texts).toContainEqual(["0", 3]);
    expect(texts).toContainEqual(['"ok"', 2]);
  });

  it("does not rewrite a line that already has ANSI", () => {
    const coloured = "\u001b[32mOK\u001b[0m";
    expect(tokenizeLogLine(coloured)).toBeNull();
    expect(colorizeLogLine(coloured)).toBe(coloured);
  });
});

describe("tokensToAnsi", () => {
  it("emits SGR indices so the live xterm theme can recolour them", () => {
    const ansi = tokensToAnsi([
      { text: "INFO", fg: 10, bold: true },
      { text: " ", fg: null },
      { text: "ready", fg: null },
    ]);
    expect(ansi).toBe("\u001b[1;92mINFO\u001b[0m ready");
  });
});

describe("colorizeLogText", () => {
  it("keeps newlines and leaves a non-log line untouched", () => {
    const text = `tail -f app.log\n${SAMPLE}\n`;
    const out = colorizeLogText(text);
    expect(out.startsWith("tail -f app.log\n")).toBe(true);
    expect(out).toContain("\u001b[");
    expect(out.endsWith("\n")).toBe(true);
  });
});

describe("paintLogText", () => {
  it("keeps original characters and can overlay a find hit", () => {
    const painted = paintLogText(SAMPLE, [{ start: SAMPLE.indexOf("INFO"), end: SAMPLE.indexOf("INFO") + 4 }], true);
    expect(painted.map((segment) => segment.text).join("")).toBe(SAMPLE);
    const hit = painted.find((segment) => segment.matchIndex === 0);
    expect(hit?.text).toBe("INFO");
    expect(hit?.fg).toBe(10);
  });
});

describe("LogColorizeStream", () => {
  it("keeps a character split across chunks whole", () => {
    const chunks: Array<string | Uint8Array> = [];
    const stream = new LogColorizeStream((data) => {
      chunks.push(data);
    }, { enabled: () => true });
    const bytes = encoded("ok 中");
    stream.writeBytes(bytes.subarray(0, bytes.length - 1));
    stream.writeBytes(Uint8Array.of(bytes[bytes.length - 1] ?? 0, 0x1b, 0x5b, 0x6d));
    const raw = chunks.at(-1);
    expect(raw).toBeInstanceOf(Uint8Array);
    expect(new TextDecoder().decode(raw as Uint8Array)).toBe("中\u001b[m");
    expect(chunks.slice(0, -1).join("")).toBe("ok ");
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  it("colours a complete line and forwards interactive bytes unchanged", () => {
    const chunks: Array<string | Uint8Array> = [];
    const stream = new LogColorizeStream((data) => {
      chunks.push(data);
    }, { enabled: () => true });

    stream.writeBytes(encoded(`${SAMPLE}\n`));
    expect(chunks).toHaveLength(1);
    expect(typeof chunks[0]).toBe("string");
    expect(chunks[0]).toContain("\u001b[");
    expect(typeof chunks[0] === "string" ? chunks[0] : "").toContain("INFO");

    const vim = encoded("\u001b[32mOK\u001b[0m");
    stream.writeBytes(vim);
    expect(chunks[1]).toBe(vim);
    stream.dispose();
  });

  it("does not hold a shell prompt", () => {
    const chunks: Array<string | Uint8Array> = [];
    const stream = new LogColorizeStream((data) => {
      chunks.push(data);
    }, { enabled: () => true });

    stream.writeBytes(encoded("[hzhy@host ~]$ "));
    expect(chunks).toEqual(["[hzhy@host ~]$ "]);
    expect(looksLikeLogPrefix("[hzhy@host ~]$ ")).toBe(false);
    stream.dispose();
  });

  it("joins a log line that arrives in two chunks", () => {
    vi.useFakeTimers();
    const chunks: Array<string | Uint8Array> = [];
    const stream = new LogColorizeStream((data) => {
      chunks.push(data);
    }, { enabled: () => true, flushDelayMs: 24 });

    stream.writeBytes(encoded("2026-09-04 14:47:51.034 [http-nio-8023-exec-7] "));
    expect(chunks).toEqual([]);
    stream.writeBytes(encoded("INFO  com.hellome.Foo - ready\n"));
    expect(chunks).toHaveLength(1);
    expect(typeof chunks[0] === "string" ? chunks[0] : "").toContain("\u001b[");
    stream.dispose();
  });

  it("passes bytes through when colouring is off", () => {
    const chunks: Array<string | Uint8Array> = [];
    const stream = new LogColorizeStream((data) => {
      chunks.push(data);
    }, { enabled: () => false });

    const bytes = encoded(`${SAMPLE}\n`);
    stream.writeBytes(bytes);
    expect(chunks).toEqual([bytes]);
    stream.dispose();
  });
});
