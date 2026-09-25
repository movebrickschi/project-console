import { beforeEach, describe, expect, it } from "vitest";

import {
  BUILTIN_EDITOR_ID,
  addTextEditor,
  listTextEditors,
  preferredEditorId,
  preferredTextEditor,
  removeTextEditor,
  setPreferredEditorId,
} from "./sftpEditors";

describe("sftpEditors", () => {
  beforeEach(() => {
    window.localStorage.clear();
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
  });
});
