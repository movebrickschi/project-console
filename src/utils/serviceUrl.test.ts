import { describe, expect, it } from "vitest";

import { extractServiceUrls } from "./serviceUrl";

describe("extractServiceUrls", () => {
  it("reads the banners real dev servers print, ANSI styling included", () => {
    expect(
      extractServiceUrls([
        "",
        "  \u001b[32m\u001b[1mVITE\u001b[0m v6.4.3  ready in 419 ms",
        "  \u001b[32m➜\u001b[0m  \u001b[1mLocal\u001b[0m:   \u001b[36mhttp://127.0.0.1:1420/\u001b[0m",
        "  \u001b[32m➜\u001b[0m  \u001b[1mNetwork\u001b[0m: \u001b[36mhttp://192.168.1.20:1420/\u001b[0m",
      ]),
    ).toEqual(["http://127.0.0.1:1420/", "http://192.168.1.20:1420/"]);

    // Uvicorn puts a parenthetical straight after the address.
    expect(
      extractServiceUrls(["INFO:     Uvicorn running on http://127.0.0.1:17888 (Press CTRL+C to quit)"]),
    ).toEqual(["http://127.0.0.1:17888/"]);
  });

  it("rewrites a wildcard bind to something the browser can actually open", () => {
    expect(extractServiceUrls(["Serving on http://0.0.0.0:8000"])).toEqual([
      "http://127.0.0.1:8000/",
    ]);
    expect(extractServiceUrls(["listening at http://[::]:3000/"])).toEqual([
      "http://127.0.0.1:3000/",
    ]);
    // A bracket that belongs to the log line, not to the host.
    expect(extractServiceUrls(["[ready] [http://localhost:4000/]"])).toEqual([
      "http://localhost:4000/",
    ]);
  });

  it("ignores addresses this machine is not serving", () => {
    expect(
      extractServiceUrls([
        "see https://vitejs.dev/guide/ for details",
        "npm notice New major version available at https://registry.npmjs.org/npm",
        "ftp://127.0.0.1:21/pub",
        "no url at all",
      ]),
    ).toEqual([]);
  });

  it("accepts a bare host:port only from a line that says it is listening", () => {
    expect(
      extractServiceUrls([
        "[bootstrap] 数据根=C:\\work\\data 端口=127.0.0.1:17888 首次运行=False 日志=on:C:\\work\\log",
      ]),
    ).toEqual(["http://127.0.0.1:17888/"]);
    expect(extractServiceUrls(["Listening on 0.0.0.0:9000"])).toEqual(["http://127.0.0.1:9000/"]);

    // An access log names the client, not the service; without the wording
    // above these would each become a bogus link.
    expect(
      extractServiceUrls([
        'INFO:     127.0.0.1:53095 - "GET /api/health HTTP/1.1" 200 OK',
        "INFO:     Started server process [36776]",
        "connected to 127.0.0.1:5432",
      ]),
    ).toEqual([]);
  });

  it("keeps the first occurrence of each address and drops sentence punctuation", () => {
    expect(
      extractServiceUrls([
        "ready on http://localhost:5173.",
        "still on http://localhost:5173.",
        "admin at http://localhost:5173/admin",
      ]),
    ).toEqual(["http://localhost:5173/", "http://localhost:5173/admin"]);
  });
});
