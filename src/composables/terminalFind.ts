import { computed, nextTick, onBeforeUnmount, ref, watch } from "vue";

import type { ISearchOptions } from "@xterm/addon-search";

import { isFindNextShortcut, isFindShortcut } from "../utils/terminalShortcuts";

export interface TerminalSearchDecorations {
  matchBackground?: string;
  matchBorder?: string;
  matchOverviewRuler: string;
  activeMatchBackground?: string;
  activeMatchBorder?: string;
  activeMatchColorOverviewRuler: string;
}

export interface TerminalSearchTarget {
  findNext(term: string, options?: ISearchOptions): boolean;
  findPrevious(term: string, options?: ISearchOptions): boolean;
  clearDecorations(): void;
  onDidChangeResults(listener: (event: { resultIndex: number; resultCount: number }) => void): {
    dispose(): void;
  };
}

/** Opaque hex so xterm's search decorations accept the colour. */
export function terminalSearchDecorations(theme: "light" | "dark"): TerminalSearchDecorations {
  const match = theme === "dark" ? "#8A6320" : "#E6B84D";
  const active = theme === "dark" ? "#FF7A5C" : "#E85D3F";
  return {
    matchBackground: match,
    matchBorder: match,
    matchOverviewRuler: match,
    activeMatchBackground: active,
    activeMatchBorder: active,
    activeMatchColorOverviewRuler: active,
  };
}

let findBarSeq = 0;

export function useTerminalFind(options: {
  active: () => boolean;
  decorations: () => TerminalSearchDecorations;
}) {
  const open = ref(false);
  const query = ref("");
  const resultIndex = ref(-1);
  const resultCount = ref(0);
  const inputEl = ref<HTMLInputElement | null>(null);
  const inputId = `terminal-find-${(findBarSeq += 1)}`;

  let search: TerminalSearchTarget | null = null;
  let disposeResults: (() => void) | null = null;
  let disposeHost: (() => void) | null = null;

  const matchLabel = computed(() => {
    if (query.value.trim() === "") {
      return "";
    }
    if (resultCount.value === 0) {
      return "无匹配";
    }
    if (resultIndex.value < 0) {
      return `${resultCount.value}+`;
    }
    return `${resultIndex.value + 1}/${resultCount.value}`;
  });

  function searchOptions(incremental: boolean): ISearchOptions {
    return {
      caseSensitive: false,
      incremental,
      decorations: options.decorations(),
    };
  }

  function apply(incremental: boolean): void {
    if (search === null) {
      return;
    }
    const term = query.value;
    if (term.trim() === "") {
      search.clearDecorations();
      resultIndex.value = -1;
      resultCount.value = 0;
      return;
    }
    search.findNext(term, searchOptions(incremental));
  }

  function openFind(): void {
    if (!options.active()) {
      return;
    }
    open.value = true;
    void nextTick(() => {
      inputEl.value?.focus();
      inputEl.value?.select();
    });
  }

  function closeFind(): void {
    open.value = false;
    query.value = "";
    resultIndex.value = -1;
    resultCount.value = 0;
    search?.clearDecorations();
  }

  function nextMatch(): void {
    if (search === null || query.value.trim() === "") {
      return;
    }
    search.findNext(query.value, searchOptions(false));
  }

  function prevMatch(): void {
    if (search === null || query.value.trim() === "") {
      return;
    }
    search.findPrevious(query.value, searchOptions(false));
  }

  function handleKey(event: KeyboardEvent): boolean {
    if (isFindShortcut(event)) {
      event.preventDefault();
      if (event.type === "keydown") {
        openFind();
      }
      return false;
    }
    if (!open.value || !options.active()) {
      return true;
    }
    if (event.key === "Escape") {
      event.preventDefault();
      if (event.type === "keydown") {
        if (query.value !== "") {
          query.value = "";
        } else {
          closeFind();
        }
      }
      return false;
    }
    if (isFindNextShortcut(event)) {
      event.preventDefault();
      if (event.type === "keydown") {
        if (event.shiftKey) {
          prevMatch();
        } else {
          nextMatch();
        }
      }
      return false;
    }
    return true;
  }

  function onFindInputKeydown(event: KeyboardEvent): void {
    // An IME is still composing (Chinese input): Enter picks the candidate,
    // it must not submit a half-typed value.
    if (event.isComposing || event.keyCode === 229) {
      return;
    }
    if (event.key === "Enter") {
      event.preventDefault();
      if (event.shiftKey) {
        prevMatch();
      } else {
        nextMatch();
      }
      return;
    }
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      // First Escape clears the query; second closes the find bar.
      if (query.value !== "") {
        query.value = "";
        return;
      }
      closeFind();
    }
  }

  function attach(addon: TerminalSearchTarget, host: HTMLElement): () => void {
    detach();
    search = addon;
    const subscription = addon.onDidChangeResults((event) => {
      resultIndex.value = event.resultIndex;
      resultCount.value = event.resultCount;
    });
    disposeResults = () => subscription.dispose();
    const onHostKey = (event: KeyboardEvent): void => {
      if (!options.active() || !isFindShortcut(event)) {
        return;
      }
      event.preventDefault();
      event.stopPropagation();
      if (event.type === "keydown") {
        openFind();
      }
    };
    host.addEventListener("keydown", onHostKey, true);
    host.addEventListener("keypress", onHostKey, true);
    disposeHost = () => {
      host.removeEventListener("keydown", onHostKey, true);
      host.removeEventListener("keypress", onHostKey, true);
    };
    return detach;
  }

  function detach(): void {
    disposeResults?.();
    disposeResults = null;
    disposeHost?.();
    disposeHost = null;
    search?.clearDecorations();
    search = null;
  }

  watch(query, () => {
    if (open.value) {
      apply(true);
    }
  });

  watch(open, (isOpen) => {
    if (isOpen) {
      window.addEventListener("keydown", onWindowKey, true);
      return;
    }
    window.removeEventListener("keydown", onWindowKey, true);
  });

  function onWindowKey(event: KeyboardEvent): void {
    if (!options.active() || !open.value) {
      return;
    }
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      if (query.value !== "") {
        query.value = "";
        return;
      }
      closeFind();
      return;
    }
    if (isFindNextShortcut(event)) {
      event.preventDefault();
      if (event.shiftKey) {
        prevMatch();
      } else {
        nextMatch();
      }
    }
  }

  onBeforeUnmount(() => {
    window.removeEventListener("keydown", onWindowKey, true);
    detach();
  });

  return {
    open,
    query,
    matchLabel,
    resultCount,
    inputEl,
    inputId,
    assignInput: (el: HTMLInputElement | null) => {
      inputEl.value = el;
    },
    attach,
    openFind,
    closeFind,
    nextMatch,
    prevMatch,
    handleKey,
    onFindInputKeydown,
  };
}
