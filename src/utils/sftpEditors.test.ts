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

  it("stores a picked program and remembers it as preferred", () => {
    const editor = addTextEditor("C:\\\\Tools\\\\notepad++.exe", "Notepad++");
    expect(listTextEditors()).toEqual([editor]);
    setPreferredEditorId(editor.id);
    expect(preferredEditorId()).toBe(editor.id);
    expect(preferredTextEditor()?.program).toBe("C:\\\\Tools\\\\notepad++.exe");
  });

  it("falls back to the built-in editor after the preferred one is removed", () => {
    const editor = addTextEditor("/usr/bin/vim", "Vim");
    setPreferredEditorId(editor.id);
    removeTextEditor(editor.id);
    expect(listTextEditors()).toEqual([]);
    expect(preferredEditorId()).toBe(BUILTIN_EDITOR_ID);
    expect(preferredTextEditor()).toBeNull();
  });

  it("replaces an existing program instead of stacking duplicates", () => {
    addTextEditor("C:\\\\App\\\\code.exe", "旧名");
    const again = addTextEditor("C:\\\\App\\\\code.exe", "VS Code");
    expect(listTextEditors()).toEqual([again]);
    expect(again.name).toBe("VS Code");
  });
});
