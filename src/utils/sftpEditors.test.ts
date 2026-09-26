import { beforeEach, describe, expect, it } from "vitest";

import {
  BUILTIN_EDITOR_ID,
  addTextEditor,
  consumeEditorsMigrationDiscarded,
  forgetProgramId,
  isProgramId,
  listTextEditors,
  preferredEditorId,
  preferredTextEditor,
  pruneUnresolvedProgramIds,
  removeTextEditor,
  setPreferredEditorId,
} from "./sftpEditors";

describe("sftpEditors", () => {
  beforeEach(() => {
    window.localStorage.clear();
    consumeEditorsMigrationDiscarded();
  });

  it("stores a picked program id and remembers it as preferred", () => {
    const editor = addTextEditor("prog-abc", "Notepad++");
    expect(listTextEditors()).toEqual([editor]);
    setPreferredEditorId(editor.id);
    expect(preferredEditorId()).toBe(editor.id);
    expect(preferredTextEditor()?.programId).toBe("prog-abc");
  });

  it("falls back to the built-in editor after the preferred one is removed", () => {
    const editor = addTextEditor("prog-vim", "Vim");
    setPreferredEditorId(editor.id);
    removeTextEditor(editor.id);
    expect(listTextEditors()).toEqual([]);
    expect(preferredEditorId()).toBe(BUILTIN_EDITOR_ID);
    expect(preferredTextEditor()).toBeNull();
  });

  it("replaces an existing program id instead of stacking duplicates", () => {
    addTextEditor("prog-code", "旧名");
    const again = addTextEditor("prog-code", "VS Code");
    expect(listTextEditors()).toEqual([again]);
    expect(again.name).toBe("VS Code");
  });

  it("drops legacy entries that still store a raw program path", () => {
    window.localStorage.setItem(
      "pc.sftp.editors",
      JSON.stringify([
        { id: "legacy", name: "Old", program: "C:\\Tools\\notepad++.exe" },
        { id: "ok", name: "OK", programId: "prog-1" },
      ]),
    );
    expect(listTextEditors()).toEqual([{ id: "ok", name: "OK", programId: "prog-1" }]);
    expect(consumeEditorsMigrationDiscarded()).toBe(1);
    expect(consumeEditorsMigrationDiscarded()).toBe(0);
  });

  it("drops non-prog program ids and resets a dangling preferred editor", () => {
    window.localStorage.setItem(
      "pc.sftp.editors",
      JSON.stringify([
        { id: "path", name: "Path", programId: "C:\\Editors\\code.exe" },
        { id: "ok", name: "OK", programId: "prog-ok" },
      ]),
    );
    window.localStorage.setItem("pc.sftp.preferredEditor", "path");
    expect(listTextEditors()).toEqual([{ id: "ok", name: "OK", programId: "prog-ok" }]);
    expect(preferredEditorId()).toBe(BUILTIN_EDITOR_ID);
    expect(consumeEditorsMigrationDiscarded()).toBe(1);
  });

  it("rejects storing a raw absolute path as a program id", () => {
    expect(() => addTextEditor("C:\\Editors\\code.exe", "Code")).toThrow(/prog/);
    expect(listTextEditors()).toEqual([]);
  });

  it("forgets every editor that still points at an expired program id", () => {
    const kept = addTextEditor("prog-keep", "Keep");
    addTextEditor("prog-gone", "Gone");
    forgetProgramId("prog-gone");
    expect(listTextEditors()).toEqual([kept]);
  });

  it("recognizes host-issued program ids only", () => {
    expect(isProgramId("prog-abc-1")).toBe(true);
    expect(isProgramId("C:\\Tools\\a.exe")).toBe(false);
    expect(isProgramId("")).toBe(false);
  });
});

  it("prunes editors whose program ids the host no longer knows", () => {
    const keep = addTextEditor("prog-keep", "Keep");
    addTextEditor("prog-gone", "Gone");
    expect(pruneUnresolvedProgramIds(["prog-keep"])).toBe(1);
    expect(listTextEditors()).toEqual([keep]);
  });
