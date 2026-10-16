import { describe, expect, it } from "vitest";

import {
  acceptDelta,
  applyPtyInput,
  buildSuggestions,
  completeKeyAction,
  draftFromBuffer,
  emptyDraft,
  extractDraftFromLine,
  fileOperandState,
  isLogName,
  isTextName,
  moveSelection,
  pathFitsCommand,
  pathLookup,
  placePopup,
  retainSelection,
  type CompleteItem,
  shellQuotePath,
} from "./commandComplete";

function history(value: string, id = value, useCount = 1) {
  return { id, value, useCount };
}

function item(overrides: Partial<CompleteItem> & Pick<CompleteItem, "insert">): CompleteItem {
  return {
    id: overrides.id ?? overrides.insert,
    kind: overrides.kind ?? "history",
    label: overrides.label ?? overrides.insert,
    insert: overrides.insert,
    description: overrides.description ?? "",
  };
}

describe("applyPtyInput", () => {
  it("appends printable text and backspaces by code point", () => {
    let state = applyPtyInput(emptyDraft(), "tai");
    expect(state).toEqual({ text: "tai", tracking: true });
    state = applyPtyInput(state, "l");
    expect(state.text).toBe("tail");
    state = applyPtyInput(state, "\u007f");
    expect(state.text).toBe("tai");
  });

  it("clears on enter, ctrl+c and ctrl+u", () => {
    expect(applyPtyInput({ text: "tail", tracking: true }, "\r")).toEqual({
      text: "",
      tracking: true,
    });
    expect(applyPtyInput({ text: "tail", tracking: true }, "\u0003")).toEqual({
      text: "",
      tracking: true,
    });
    expect(applyPtyInput({ text: "tail -f", tracking: true }, "\u0015")).toEqual({
      text: "",
      tracking: true,
    });
  });

  it("deletes the last word on ctrl+w", () => {
    expect(applyPtyInput({ text: "tail -f app", tracking: true }, "\u0017").text).toBe("tail -f ");
  });

  it("drops tracking on escape sequences so arrows do not invent a draft", () => {
    expect(applyPtyInput({ text: "tail", tracking: true }, "\u001b[A")).toEqual({
      text: "",
      tracking: false,
    });
  });
});

describe("extractDraftFromLine", () => {
  it("reads the command after a typical bash prompt", () => {
    expect(extractDraftFromLine("[user@host app]$ tail -f")).toBe("tail -f");
    expect(extractDraftFromLine("[user@host app]$tail")).toBe("tail");
    expect(extractDraftFromLine("root@box:/var/log# ")).toBe("");
    expect(extractDraftFromLine("  12 some source line")).toBeNull();
  });
});

describe("draftFromBuffer", () => {
  it("uses the cursor row", () => {
    const lines = ["[user@host]$ tail"];
    expect(
      draftFromBuffer({
        cursorX: 17,
        cursorY: 0,
        baseY: 0,
        getLine: (y) => ({
          translateToString: () => lines[y] ?? "",
        }),
      }),
    ).toBe("tail");
  });

  it("reads baseY + cursorY so scrollback does not hide the prompt", () => {
    const lines = ["welcome motd", "login ok", "[user@host]$ ls"];
    expect(
      draftFromBuffer({
        cursorX: 16,
        cursorY: 0,
        baseY: 2,
        getLine: (y) => ({
          translateToString: () => lines[y] ?? "",
        }),
      }),
    ).toBe("ls");
  });

  it("returns null on the alternate screen", () => {
    expect(
      draftFromBuffer({
        cursorX: 0,
        cursorY: 0,
        type: "alternate",
        getLine: () => ({ translateToString: () => "[user@host]$ tail" }),
      }),
    ).toBeNull();
  });
});

describe("pathLookup", () => {
  it("splits a typed path into the directory and leftover prefix", () => {
    expect(pathLookup("tail /var/lo")).toMatchObject({
      dir: "/var",
      prefix: "lo",
      relative: false,
      mode: "replace",
    });
    expect(pathLookup("tail /")).toMatchObject({ dir: "/", prefix: "", relative: false });
    expect(pathLookup("cd ~/work/ap")).toMatchObject({ dir: "~/work", prefix: "ap" });
  });

  it("lists the working directory when a file-taking command is ready", () => {
    expect(pathLookup("tail -f ", "/var/log")).toEqual({
      dir: "/var/log",
      prefix: "",
      relative: true,
      mode: "append",
      kind: "log",
    });
    expect(pathLookup("tail -f app", "/var/log")).toMatchObject({
      dir: "/var/log",
      prefix: "app",
      mode: "replace",
    });
    expect(pathLookup("cd ", "/home/app")).toMatchObject({ kind: "dir", mode: "append" });
    expect(pathLookup("tail")).toBeNull();
    expect(pathLookup("tail -n ")).toBeNull();
    expect(pathLookup("grep ")).toBeNull();
    expect(pathLookup("grep foo ", "/opt")).toMatchObject({ kind: "text", mode: "append" });
    expect(pathLookup("echo /tmp/app")).toBeNull();
    expect(pathLookup("ps /var/log")).toBeNull();
    expect(pathLookup("kill /proc/1")).toBeNull();
  });
});

describe("fileOperandState", () => {
  it("knows when tail/grep/cd want a file or directory", () => {
    expect(fileOperandState("tail")).toBe("none");
    expect(fileOperandState("tail ")).toBe("append");
    expect(fileOperandState("tail -f")).toBe("append");
    expect(fileOperandState("tail -n")).toBe("none");
    expect(fileOperandState("tail -n 80 ")).toBe("append");
    expect(fileOperandState("grep foo")).toBe("none");
    expect(fileOperandState("sudo tail -f ")).toBe("append");
    expect(fileOperandState("git add ")).toBe("append");
  });
});

describe("isLogName", () => {
  it("recognises common log file names", () => {
    expect(isLogName("app.log")).toBe(true);
    expect(isLogName("hellome-server.log")).toBe(true);
    expect(isLogName("debug.log.1")).toBe(true);
    expect(isLogName("access_log")).toBe(true);
    expect(isLogName("syslog")).toBe(true);
    expect(isLogName("README.md")).toBe(false);
    expect(isLogName("app.png")).toBe(false);
    expect(isLogName("app.txt")).toBe(false);
    expect(isLogName("hellome-server-audit.2026-09-03.0.log.gz")).toBe(true);
  });
});

describe("pathFitsCommand", () => {
  it("keeps only entries the command can actually open", () => {
    expect(pathFitsCommand({ name: "access.log", path: "/var/log/access.log", isDir: false }, "log")).toBe(
      true,
    );
    expect(pathFitsCommand({ name: "logs", path: "/var/logs", isDir: true }, "log")).toBe(true);
    expect(pathFitsCommand({ name: "README.md", path: "/app/README.md", isDir: false }, "log")).toBe(
      false,
    );
    expect(pathFitsCommand({ name: "bin", path: "/app/bin", isDir: true }, "log")).toBe(false);
    expect(
      pathFitsCommand(
        {
          name: "hellome-server-audit.2026-09-03.0.log.gz",
          path: "/var/log/hellome-server-audit.2026-09-03.0.log.gz",
          isDir: false,
        },
        "log",
      ),
    ).toBe(false);
    expect(
      pathFitsCommand(
        { name: "hellome-server-audit.log", path: "/var/log/hellome-server-audit.log", isDir: false },
        "log",
      ),
    ).toBe(true);
    expect(pathFitsCommand({ name: "main.rs", path: "/app/main.rs", isDir: false }, "text")).toBe(true);
    expect(pathFitsCommand({ name: "app.png", path: "/app/app.png", isDir: false }, "text")).toBe(false);
    expect(pathFitsCommand({ name: "src", path: "/app/src", isDir: true }, "dir")).toBe(true);
    expect(pathFitsCommand({ name: "app.log", path: "/app/app.log", isDir: false }, "dir")).toBe(false);
    expect(isTextName("Makefile")).toBe(true);
    expect(isTextName("photo.jpg")).toBe(false);
    expect(isTextName("node")).toBe(false);
  });
});

describe("buildSuggestions", () => {
  const common = {
    includeHistory: true,
    includeFlags: true,
    includePaths: true,
  };

  it("lists matching history then flags for a typed program", () => {
    const items = buildSuggestions({
      ...common,
      draft: "tail",
      history: [
        history('tail log.log | grep "429"', "h1", 4),
        history("tail -f hellome-server.log", "h2", 2),
        history("ls -la", "h3", 1),
      ],
    });
    expect(items.map((entry) => entry.label)).toEqual([
      'tail log.log | grep "429"',
      "tail -f hellome-server.log",
      "-f",
      "-n",
      "-r",
      "-q",
      "-v",
    ]);
    expect(items[0]?.kind).toBe("history");
    expect(items[0]?.description).toContain("4");
    expect(items.find((entry) => entry.label === "-f")?.description).toContain("跟随");
  });

  it("completes a partial program name from the catalog", () => {
    const items = buildSuggestions({
      ...common,
      draft: "tai",
      history: [],
    });
    expect(items.some((entry) => entry.label === "tail" && entry.insert === "tail ")).toBe(true);
  });

  it("filters flags from a dashed prefix and git subcommands from the second token", () => {
    const flags = buildSuggestions({
      ...common,
      draft: "tail -",
      history: [],
    });
    expect(flags.every((entry) => entry.label.startsWith("-"))).toBe(true);

    const git = buildSuggestions({
      ...common,
      draft: "git sta",
      history: [],
    });
    expect(git.map((entry) => entry.label)).toContain("status");
    expect(git.find((entry) => entry.label === "status")?.insert).toBe("git status ");
  });

  it("does not offer git subcommands after a subcommand is already chosen", () => {
    const items = buildSuggestions({
      ...common,
      draft: "git commit ",
      history: [],
    });
    expect(items.some((entry) => entry.label === "status")).toBe(false);
  });

  it("inserts path tokens over the last field", () => {
    const items = buildSuggestions({
      ...common,
      draft: "tail /var/lo",
      history: [],
      pathRelative: false,
      paths: [
        { name: "log", path: "/var/log", isDir: true },
        { name: "local", path: "/var/local", isDir: false },
      ],
    });
    expect(items.find((entry) => entry.label === "log")?.insert).toBe("tail /var/log/");
    expect(items.find((entry) => entry.label === "local")).toBeUndefined();
  });

  it("lists log files first after tail -f", () => {
    const items = buildSuggestions({
      ...common,
      draft: "tail -f ",
      history: [history("tail -f README.md"), history("tail -f access.log")],
      pathMode: "append",
      pathRelative: true,
      operandKind: "log",
      paths: [
        { name: "bin", path: "/var/log/bin", isDir: true },
        { name: "README.md", path: "/var/log/README.md", isDir: false },
        { name: "hellome-server-audit.2026-09-03.0.log.gz", path: "/var/log/a.log.gz", isDir: false },
        { name: "hellome-server.log", path: "/var/log/hellome-server.log", isDir: false },
        { name: "access.log", path: "/var/log/access.log", isDir: false },
      ],
    });
    expect(items.map((entry) => entry.label)).toEqual(["access.log", "hellome-server.log"]);
    expect(items.every((entry) => entry.isDir !== true)).toBe(true);
    expect(items.find((entry) => entry.label === "access.log")?.insert).toBe("tail -f access.log ");
    expect(items.find((entry) => entry.label === "access.log")?.description).toBe("日志文件");
  });

  it("only offers text files that vim can open", () => {
    const items = buildSuggestions({
      ...common,
      draft: "vim ",
      history: [],
      pathMode: "append",
      pathRelative: true,
      operandKind: "text",
      paths: [
        { name: "main.rs", path: "/app/main.rs", isDir: false },
        { name: "app.png", path: "/app/app.png", isDir: false },
        { name: "src", path: "/app/src", isDir: true },
      ],
    });
    const labels = items.map((entry) => entry.label);
    expect(labels).toContain("main.rs");
    expect(labels).toContain("src");
    expect(labels).not.toContain("app.png");
  });

  it("only offers archives to tar", () => {
    const items = buildSuggestions({
      ...common,
      draft: "tar -xzf ",
      history: [],
      pathMode: "append",
      pathRelative: true,
      operandKind: "archive",
      paths: [
        { name: "app.tar.gz", path: "/app/app.tar.gz", isDir: false },
        { name: "notes.txt", path: "/app/notes.txt", isDir: false },
        { name: "dist", path: "/app/dist", isDir: true },
      ],
    });
    const labels = items.map((entry) => entry.label);
    expect(labels).toContain("app.tar.gz");
    expect(labels).toContain("dist");
    expect(labels).not.toContain("notes.txt");
  });

  it("does not list files for commands that cannot open them", () => {
    const items = buildSuggestions({
      ...common,
      draft: "echo /tmp/app",
      history: [],
      paths: [
        { name: "app.log", path: "/tmp/app.log", isDir: false },
        { name: "bin", path: "/tmp/bin", isDir: true },
      ],
    });
    expect(items.filter((entry) => entry.kind === "path")).toEqual([]);
  });

  it("only offers directories to cd", () => {
    const items = buildSuggestions({
      ...common,
      draft: "cd ",
      history: [],
      pathMode: "append",
      pathRelative: true,
      operandKind: "dir",
      paths: [
        { name: "src", path: "/home/src", isDir: true },
        { name: "app.log", path: "/home/app.log", isDir: false },
      ],
    });
    expect(items.map((entry) => entry.label)).toContain("src");
    expect(items.map((entry) => entry.label)).not.toContain("app.log");
  });

  it("respects the include toggles", () => {
    const items = buildSuggestions({
      draft: "tail",
      history: [history("tail -f app.log")],
      includeHistory: false,
      includeFlags: false,
      includePaths: false,
    });
    expect(items).toEqual([]);
  });
});

describe("acceptDelta", () => {
  it("sends only the suffix when the draft is a prefix", () => {
    expect(acceptDelta("tail", item({ insert: "tail -f app.log" }))).toEqual({
      send: " -f app.log",
      nextDraft: "tail -f app.log",
    });
    expect(acceptDelta("tai", item({ insert: "tail " }))).toEqual({
      send: "l ",
      nextDraft: "tail ",
    });
  });

  it("backspaces to the shared prefix when the last token is replaced", () => {
    const result = acceptDelta("ls /tmp", item({ insert: "ls /var/" }));
    expect(result.nextDraft).toBe("ls /var/");
    expect(result.send.startsWith("\u007f\u007f\u007f")).toBe(true);
    expect(result.send.endsWith("var/")).toBe(true);
  });
});

describe("selection helpers", () => {
  it("keeps the same item when the list is rebuilt", () => {
    const items = [item({ id: "a", insert: "a" }), item({ id: "b", insert: "b" })];
    expect(retainSelection(items, "b")).toBe(1);
    expect(retainSelection(items, "gone")).toBe(0);
    expect(moveSelection(3, 0, -1)).toBe(2);
    expect(moveSelection(3, 2, 1)).toBe(0);
  });
});

describe("completeKeyAction", () => {
  const down = {
    type: "keydown",
    ctrlKey: false,
    altKey: false,
    metaKey: false,
    shiftKey: false,
  };

  it("owns arrows, tab and escape only while the overlay is open", () => {
    expect(completeKeyAction({ ...down, key: "Tab" }, true)).toBe("accept");
    expect(completeKeyAction({ ...down, key: "ArrowUp" }, true)).toBe("up");
    expect(completeKeyAction({ ...down, key: "Escape" }, true)).toBe("close");
    expect(completeKeyAction({ ...down, key: "Enter" }, true)).toBeNull();
    expect(completeKeyAction({ ...down, key: "Tab" }, false)).toBeNull();
    expect(completeKeyAction({ ...down, key: "Tab", shiftKey: true }, true)).toBeNull();
  });
});

describe("placePopup", () => {
  it("sits below the cursor when there is room, otherwise flips above", () => {
    expect(
      placePopup({
        cursorX: 40,
        cursorY: 20,
        cellHeight: 16,
        hostWidth: 800,
        hostHeight: 400,
        popupWidth: 320,
        popupHeight: 220,
      }),
    ).toEqual({ left: 40, top: 26, placement: "below" });

    const flipped = placePopup({
      cursorX: 40,
      cursorY: 360,
      cellHeight: 16,
      hostWidth: 800,
      hostHeight: 400,
      popupWidth: 320,
      popupHeight: 220,
    });
    expect(flipped.placement).toBe("above");
    expect(flipped.top).toBeLessThan(360);
  });
});

describe("shellQuotePath", () => {
  it("leaves ordinary paths alone and quotes ones with spaces or quotes", () => {
    expect(shellQuotePath("/var/log/app.log")).toBe("/var/log/app.log");
    expect(shellQuotePath("my app.log")).toBe("'my app.log'");
    expect(shellQuotePath("it's")).toBe("'it'\\''s'");
    expect(shellQuotePath("~/My Docs/")).toBe("~/'My Docs'/");
  });

  it("quotes a spaced file name when a path suggestion is accepted", () => {
    const items = buildSuggestions({
      draft: "cat ",
      history: [],
      paths: [{ name: "my app.log", path: "/srv/my app.log", isDir: false }],
      includeHistory: false,
      includeFlags: false,
      includePaths: true,
      pathMode: "append",
      pathRelative: true,
      operandKind: "any",
    });
    expect(items[0]?.insert).toBe("cat 'my app.log' ");
  });
});
