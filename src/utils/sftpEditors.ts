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

/** How many remembered editors were dropped during the latest migration pass. */
let discardedOnLoad = 0;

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

/**
 * Opaque host-issued program ids look like `prog-…`. Anything else is a legacy
 * absolute path (or junk) and must not be persisted or sent to `open_local_path`.
 */
export function isProgramId(value: string): boolean {
  const trimmed = value.trim();
  return /^prog-[A-Za-z0-9-]+$/.test(trimmed);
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
    isProgramId(record.programId)
  );
}

function persistEditors(editors: SftpTextEditor[]): void {
  window.localStorage.setItem(EDITORS_KEY, JSON.stringify(editors));
  const preferred = preferredEditorId();
  if (preferred !== BUILTIN_EDITOR_ID && !editors.some((item) => item.id === preferred)) {
    setPreferredEditorId(BUILTIN_EDITOR_ID);
  }
}

/**
 * Lists remembered editors.
 *
 * Entries that still carry a legacy raw `program` path, a non-`prog-` id, or
 * otherwise cannot be resolved as a host program id are dropped so the
 * operator must pick again through the secure dialog.
 */
export function listTextEditors(): SftpTextEditor[] {
  const items = readJson<unknown[]>(EDITORS_KEY, []);
  const valid = items.filter(isValidEditor);
  const dropped = items.length - valid.length;
  if (dropped > 0) {
    discardedOnLoad += dropped;
  }
  const preferred = preferredEditorId();
  const preferredMissing =
    preferred !== BUILTIN_EDITOR_ID && !valid.some((item) => item.id === preferred);
  if (dropped > 0 || preferredMissing) {
    persistEditors(valid);
  }
  return valid;
}

/**
 * Returns (and clears) how many editors were discarded since the last consume.
 *
 * Used once at app start to show a one-time migration toast.
 */
export function consumeEditorsMigrationDiscarded(): number {
  const count = discardedOnLoad;
  discardedOnLoad = 0;
  return count;
}

export function addTextEditor(programId: string, name?: string): SftpTextEditor {
  const trimmed = programId.trim();
  if (!isProgramId(trimmed)) {
    throw new Error("programId must be a host-issued prog-… id");
  }
  const editor: SftpTextEditor = {
    id: `editor-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`,
    name: (name?.trim() || "编辑器").slice(0, 80),
    programId: trimmed,
  };
  const next = [
    ...listTextEditors().filter((item) => item.programId !== editor.programId),
    editor,
  ];
  persistEditors(next);
  return editor;
}

export function removeTextEditor(id: string): void {
  const next = listTextEditors().filter((item) => item.id !== id);
  persistEditors(next);
  if (preferredEditorId() === id) {
    setPreferredEditorId(BUILTIN_EDITOR_ID);
  }
}

/** Drops every remembered editor that still points at an expired program id. */
export function forgetProgramId(programId: string): void {
  const trimmed = programId.trim();
  const next = listTextEditors().filter((item) => item.programId !== trimmed);
  persistEditors(next);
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

/**
 * Drops remembered editors whose `programId` the desktop host no longer
 * knows (typical after an app restart). Returns how many were removed.
 */
export function pruneUnresolvedProgramIds(knownIds: Iterable<string>): number {
  const known = new Set(knownIds);
  const before = listTextEditors();
  const kept = before.filter((item) => known.has(item.programId));
  if (kept.length === before.length) {
    return 0;
  }
  persistEditors(kept);
  return before.length - kept.length;
}
