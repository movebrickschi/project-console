/** Glyphs the shell draws inline, so the icon rail needs no font or asset. */
export type IconName =
  | "projects"
  | "runs"
  | "hosts"
  | "console"
  | "terminal"
  | "files"
  | "settings"
  | "chevron";

/** One editable environment variable row. */
export interface EnvEntry {
  key: string;
  value: string;
}
