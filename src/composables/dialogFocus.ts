import { nextTick, onBeforeUnmount, onMounted, watch, type Ref } from "vue";

/** Elements a keyboard user can land on inside a dialog. */
export const FOCUSABLE_SELECTOR =
  'button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';

export function focusablesIn(root: HTMLElement | null): HTMLElement[] {
  if (root === null) {
    return [];
  }
  return [...root.querySelectorAll<HTMLElement>(FOCUSABLE_SELECTOR)].filter(
    (element) => !element.hasAttribute("disabled") && element.tabIndex !== -1,
  );
}

export interface DialogFocusOptions {
  /** Whether the dialog is showing. */
  isOpen: () => boolean;
  /** The element with `role="dialog"`. */
  root: Ref<HTMLElement | null>;
  /** Keep Tab inside the dialog (skip when the dialog already traps it). */
  trap?: boolean;
  /** Move focus into the dialog on open (skip when it focuses a field itself). */
  initialFocus?: boolean;
}

/**
 * Modal focus handling shared by the dialogs: on open, focus moves inside
 * (so keystrokes no longer reach the terminal underneath); Tab stays inside;
 * on close or unmount, focus goes back to whatever opened the dialog.
 */
export function useDialogFocus(options: DialogFocusOptions): void {
  let opener: HTMLElement | null = null;

  function remember(): void {
    const active = document.activeElement;
    opener =
      active instanceof HTMLElement && active !== document.body && !options.root.value?.contains(active)
        ? active
        : null;
  }

  function restore(): void {
    const target = opener;
    opener = null;
    if (target === null || !target.isConnected) {
      return;
    }
    const active = document.activeElement;
    // Leave focus alone if something else (another dialog, a new tab) took it.
    if (active === null || active === document.body || !active.isConnected) {
      target.focus();
    }
  }

  async function focusInside(): Promise<void> {
    await nextTick();
    const root = options.root.value;
    if (root === null || root.contains(document.activeElement)) {
      return;
    }
    const first = focusablesIn(root)[0];
    if (first !== undefined) {
      first.focus();
    } else {
      if (!root.hasAttribute("tabindex")) {
        root.setAttribute("tabindex", "-1");
      }
      root.focus();
    }
  }

  function onKeydown(event: KeyboardEvent): void {
    if (event.key !== "Tab" || !options.isOpen()) {
      return;
    }
    const root = options.root.value;
    const active = document.activeElement;
    // A nested dialog (confirm on top of this one) owns its own Tab cycle.
    const owner = active instanceof Element ? active.closest('[aria-modal="true"]') : null;
    if (root === null || (owner !== null && owner !== root)) {
      return;
    }
    const items = focusablesIn(root);
    if (items.length === 0) {
      event.preventDefault();
      return;
    }
    const first = items[0];
    const last = items[items.length - 1];
    const outside = !(active instanceof Node) || !root.contains(active);
    if (event.shiftKey) {
      if (outside || active === first || active === root) {
        event.preventDefault();
        last?.focus();
      }
    } else if (outside || active === last) {
      event.preventDefault();
      first?.focus();
    }
  }

  watch(
    options.isOpen,
    (open, wasOpen) => {
      if (open && wasOpen !== true) {
        remember();
        if (options.initialFocus !== false) {
          void focusInside();
        }
      } else if (!open && wasOpen === true) {
        void nextTick(restore);
      }
    },
    { immediate: true },
  );

  if (options.trap !== false) {
    onMounted(() => document.addEventListener("keydown", onKeydown, true));
  }
  onBeforeUnmount(() => {
    if (options.trap !== false) {
      document.removeEventListener("keydown", onKeydown, true);
    }
    if (options.isOpen()) {
      restore();
    }
  });
}
/**
 * True while a popup inside `root` (a SelectMenu listbox) is open. A dialog's
 * Escape handler should leave that key to the popup, so the first Esc closes
 * the menu and only the next one closes the dialog.
 */
export function hasOpenPopup(root: HTMLElement | null): boolean {
  return root?.querySelector('[aria-haspopup="listbox"][aria-expanded="true"]') != null;
}
