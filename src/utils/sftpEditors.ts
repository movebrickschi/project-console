const EDITORS_KEY = "pc.sftp.editors";
const PREFERRED_KEY = "pc.sftp.preferredEditor";

export const BUILTIN_EDITOR_ID = "builtin";

/**
 * A remembered local text editor.
 *
 * `programId` is an opaque id issued by the desktop host when the operator
 * picks an executable. Raw program paths are never stored in the WebView.
 */
export interface SftpTextEditor {
  id: string;
  name: string;
  programId: string;
}

function readJson<T>(key: string, fallback: T): T {
  try {
    const raw = window.localStorage.getItem(key);
    if (raw === null || raw === "") {
      return fallback;
    }
    return JSON.parse(raw) as T;
  } catch {
    return fallback;
  }
}

function isValidEditor(item: unknown): item is SftpTextEditor {
  if (item === null || typeof item !== "object") {
    return false;
  }
  const record = item as Record<string, unknown>;
  return (
    typeof record.id === "string" &&
    record.id !== "" &&
    typeof record.name === "string" &&
    record.name.trim() !== "" &&
    typeof record.programId === "string" &&
    record.programId.trim() !== ""
  );
}

/**
 * Lists remembered editors.
 *
 * Entries that still carry a legacy raw `program` path (pre-allowlist builds)
 * are dropped so the operator must pick again through the secure dialog.
 */
export function listTextEditors(): SftpTextEditor[] {
  const items = readJson<unknown[]>(EDITORS_KEY, []);
  const valid = items.filter(isValidEditor);
  if (valid.length !== items.length) {
    window.localStorage.setItem(EDITORS_KEY, JSON.stringify(valid));
  }
  return valid;
}

export function addTextEditor(programId: string, name?: string): SftpTextEditor {
  const trimmed = programId.trim();
  const editor: SftpTextEditor = {
    id: `editor-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`,
    name: (name?.trim() || "编辑器").slice(0, 80),
    programId: trimmed,
  };
  const next = [
    ...listTextEditors().filter((item) => item.programId !== editor.programId),
    editor,
  ];
  window.localStorage.setItem(EDITORS_KEY, JSON.stringify(next));
  return editor;
}

export function removeTextEditor(id: string): void {
  const next = listTextEditors().filter((item) => item.id !== id);
  window.localStorage.setItem(EDITORS_KEY, JSON.stringify(next));
  if (preferredEditorId() === id) {
    setPreferredEditorId(BUILTIN_EDITOR_ID);
  }
}

export function preferredEditorId(): string {
  return window.localStorage.getItem(PREFERRED_KEY) || BUILTIN_EDITOR_ID;
}

export function setPreferredEditorId(id: string): void {
  window.localStorage.setItem(PREFERRED_KEY, id);
}

export function preferredTextEditor(): SftpTextEditor | null {
  const id = preferredEditorId();
  if (id === BUILTIN_EDITOR_ID) {
    return null;
  }
  return listTextEditors().find((item) => item.id === id) ?? null;
}
