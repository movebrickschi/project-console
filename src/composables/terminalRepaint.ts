/**
 * Asks the program behind a re-attached terminal to repaint itself.
 *
 * Replay is byte-exact, but the daemon only keeps a bounded tail. A full-screen
 * program (Grok, vim, htop, ...) drew its screen long ago and since then only
 * sends small diffs, so replaying the tail into a fresh terminal leaves it
 * black with a lone cursor. Changing the PTY size makes ConPTY / the remote
 * shell send a full redraw (and the program gets its resize signal), which
 * restores the screen. The final size is the real one, so nothing is lost.
 */
export interface RepaintNudgeOptions {
  /** Whether the terminal is visible and fitted, so its size is real. */
  ready: () => boolean;
  /** The fitted terminal size. */
  size: () => { cols: number; rows: number } | null;
  /** Sends one PTY resize and resolves once the daemon accepted it. */
  resize: (cols: number, rows: number) => Promise<void>;
}

export interface RepaintNudge {
  /** Marks that a replay landed and the screen may need a redraw. */
  arm: () => void;
  /** Runs the redraw now if armed and the terminal is ready. */
  run: () => Promise<void>;
}

export function createRepaintNudge(options: RepaintNudgeOptions): RepaintNudge {
  let armed = false;
  let running = false;

  async function run(): Promise<void> {
    if (!armed || running || !options.ready()) {
      return;
    }
    const size = options.size();
    if (size === null || size.cols < 2 || size.rows < 2) {
      return;
    }
    armed = false;
    running = true;
    try {
      await options.resize(size.cols, size.rows - 1);
      await options.resize(size.cols, size.rows);
    } finally {
      running = false;
    }
  }

  return {
    arm: () => {
      armed = true;
    },
    run,
  };
}