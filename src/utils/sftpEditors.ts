import { localBaseName } from "./posix";

const EDITORS_KEY = "pc.sftp.editors";
const PREFERRED_KEY = "pc.sftp.preferredEditor";

export const BUILTIN_EDITOR_ID = "builtin";

export interface SftpTextEditor {
  id: string;
  name: string;
  program: string;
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

export function listTextEditors(): SftpTextEditor[] {
  const items = readJson<SftpTextEditor[]>(EDITORS_KEY, []);
  return items.filter(
    (item) =>
      typeof item.id === "string" &&
      item.id !== "" &&
      typeof item.name === "string" &&
      item.name.trim() !== "" &&
      typeof item.program === "string" &&
      item.program.trim() !== "",
  );
}

export function addTextEditor(program: string, name?: string): SftpTextEditor {
  const trimmed = program.trim();
  const editor: SftpTextEditor = {
    id: `editor-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`,
    name: (name?.trim() || localBaseName(trimmed) || "编辑器").slice(0, 80),
    program: trimmed,
  };
  const next = [...listTextEditors().filter((item) => item.program !== editor.program), editor];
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
