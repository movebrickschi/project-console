import { autocompletion, closeBrackets, closeBracketsKeymap, completionKeymap } from "@codemirror/autocomplete";
import { defaultKeymap, history, historyKeymap, indentWithTab } from "@codemirror/commands";
import { css } from "@codemirror/lang-css";
import { html } from "@codemirror/lang-html";
import { javascript } from "@codemirror/lang-javascript";
import { json } from "@codemirror/lang-json";
import { markdown } from "@codemirror/lang-markdown";
import { php } from "@codemirror/lang-php";
import { python } from "@codemirror/lang-python";
import { rust } from "@codemirror/lang-rust";
import { sql } from "@codemirror/lang-sql";
import { xml } from "@codemirror/lang-xml";
import {
  bracketMatching,
  foldGutter,
  foldKeymap,
  indentOnInput,
  indentUnit,
  StreamLanguage,
  syntaxHighlighting,
} from "@codemirror/language";
import { dockerFile } from "@codemirror/legacy-modes/mode/dockerfile";
import { go } from "@codemirror/legacy-modes/mode/go";
import { nginx } from "@codemirror/legacy-modes/mode/nginx";
import { powerShell } from "@codemirror/legacy-modes/mode/powershell";
import { properties } from "@codemirror/legacy-modes/mode/properties";
import { shell } from "@codemirror/legacy-modes/mode/shell";
import { toml } from "@codemirror/legacy-modes/mode/toml";
import { yaml } from "@codemirror/legacy-modes/mode/yaml";
import { highlightSelectionMatches, search, searchKeymap } from "@codemirror/search";
import { EditorState, type Extension } from "@codemirror/state";
import {
  crosshairCursor,
  drawSelection,
  dropCursor,
  EditorView,
  highlightActiveLine,
  highlightActiveLineGutter,
  highlightSpecialChars,
  keymap,
  lineNumbers,
  rectangularSelection,
} from "@codemirror/view";
import { classHighlighter } from "@lezer/highlight";

import type { EditorLanguage } from "../utils/editorLanguage";

/** 按文件语言装上对应的 CodeMirror 语法。未知语言不加高亮。 */
export function languageExtension(language: EditorLanguage): Extension {
  switch (language) {
    case "nginx":
      return StreamLanguage.define(nginx);
    case "json":
      return json();
    case "javascript":
      return javascript();
    case "typescript":
      return javascript({ typescript: true });
    case "html":
      return html();
    case "css":
      return css();
    case "xml":
      return xml();
    case "markdown":
      return markdown();
    case "yaml":
      return StreamLanguage.define(yaml);
    case "python":
      return python();
    case "sql":
      return sql();
    case "php":
      return php();
    case "rust":
      return rust();
    case "go":
      return StreamLanguage.define(go);
    case "shell":
      return StreamLanguage.define(shell);
    case "powershell":
      return StreamLanguage.define(powerShell);
    case "toml":
      return StreamLanguage.define(toml);
    case "ini":
      return StreamLanguage.define(properties);
    case "dockerfile":
      return StreamLanguage.define(dockerFile);
    case "plain":
      return [];
  }
}

export function wrapExtension(wrap: boolean): Extension {
  return wrap ? EditorView.lineWrapping : [];
}

/**
 * 编辑器主题走 CSS 变量，随 `data-theme` 切换，不必重建 EditorView。
 * 语法色在 `code-editor.css` 里用 `.tok-*` 上色。
 */
const editorTheme = EditorView.theme({
  "&": {
    height: "100%",
    backgroundColor: "var(--surface-code)",
    color: "var(--text-default)",
    fontSize: "13px",
  },
  "&.cm-focused": {
    outline: "1px solid var(--accent)",
  },
  ".cm-scroller": {
    overflow: "auto",
    fontFamily: "var(--font-mono)",
    lineHeight: "1.55",
  },
  ".cm-content": {
    caretColor: "var(--accent)",
    padding: "8px 0",
  },
  ".cm-gutters": {
    backgroundColor: "var(--surface-code)",
    color: "var(--text-muted)",
    border: "none",
    borderRight: "1px solid var(--line-soft)",
  },
  ".cm-lineNumbers .cm-gutterElement": {
    minWidth: "2.6em",
    padding: "0 8px 0 6px",
  },
  ".cm-activeLine": {
    backgroundColor: "var(--surface-hover)",
  },
  ".cm-activeLineGutter": {
    backgroundColor: "var(--surface-hover)",
    color: "var(--text-strong)",
  },
  ".cm-cursor, .cm-dropCursor": {
    borderLeftColor: "var(--accent)",
  },
  "&.cm-focused > .cm-scroller > .cm-selectionLayer .cm-selectionBackground, .cm-selectionBackground": {
    backgroundColor: "var(--accent-soft) !important",
  },
  ".cm-selectionMatch": {
    backgroundColor: "var(--state-info-soft)",
  },
  ".cm-matchingBracket": {
    outline: "1px solid var(--line-strong)",
    backgroundColor: "var(--surface-active)",
  },
  ".cm-nonmatchingBracket": {
    backgroundColor: "var(--state-error-soft)",
  },
  ".cm-foldGutter .cm-gutterElement": {
    padding: "0 4px",
  },
  ".cm-tooltip": {
    backgroundColor: "var(--surface-raised)",
    color: "var(--text-default)",
    border: "1px solid var(--line-soft)",
    boxShadow: "var(--shadow-md)",
  },
  ".cm-panels": {
    backgroundColor: "var(--surface-raised)",
    color: "var(--text-default)",
    borderBottom: "1px solid var(--line-soft)",
  },
  ".cm-panels-bottom": {
    borderTop: "1px solid var(--line-soft)",
    borderBottom: "none",
  },
  ".cm-searchMatch": {
    backgroundColor: "var(--state-warn-soft)",
  },
  ".cm-searchMatch-selected": {
    backgroundColor: "var(--accent-soft)",
  },
  ".cm-textfield": {
    minHeight: "26px",
    padding: "2px 8px",
    border: "1px solid transparent",
    borderRadius: "var(--radius-sm)",
    backgroundColor: "var(--surface-control)",
    color: "var(--text-default)",
    fontFamily: "var(--font-sans)",
  },
  ".cm-button": {
    minHeight: "26px",
    padding: "0 8px",
    border: "1px solid transparent",
    borderRadius: "var(--radius-sm)",
    backgroundColor: "var(--surface-control)",
    color: "var(--text-default)",
    fontFamily: "var(--font-sans)",
    fontWeight: "600",
    cursor: "pointer",
  },
  ".cm-panel.cm-search label": {
    fontSize: "12px",
  },
});

/** CodeMirror 基础扩展：行号、搜索、括号、补全、历史。不含语言与换行（用 Compartment）。 */
export function coreEditorExtensions(): Extension[] {
  return [
    lineNumbers(),
    highlightActiveLineGutter(),
    highlightSpecialChars(),
    history(),
    foldGutter(),
    drawSelection(),
    dropCursor(),
    EditorState.allowMultipleSelections.of(true),
    EditorState.tabSize.of(4),
    indentUnit.of("    "),
    indentOnInput(),
    syntaxHighlighting(classHighlighter),
    bracketMatching(),
    closeBrackets(),
    autocompletion(),
    rectangularSelection(),
    crosshairCursor(),
    highlightActiveLine(),
    highlightSelectionMatches(),
    search({ top: true }),
    keymap.of([
      ...closeBracketsKeymap,
      ...defaultKeymap,
      ...searchKeymap,
      ...historyKeymap,
      ...foldKeymap,
      ...completionKeymap,
      indentWithTab,
    ]),
    editorTheme,
    EditorView.editorAttributes.of({ class: "code-editor" }),
  ];
}
