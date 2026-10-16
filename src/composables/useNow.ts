import { onScopeDispose, ref, type Ref } from "vue";

const TICK_MS = 1_000;

const now = ref(Date.now());
let timer: number | null = null;
let subscribers = 0;

/**
 * Shared one-second clock used for run durations.
 *
 * A single interval feeds every consumer, so a long command list never
 * schedules more than one timer.
 */
export function useNow(): Ref<number> {
  subscribers += 1;
  if (timer === null) {
    // The clock stops while nobody watches; without this the first second
    // after a remount shows durations computed from the old time.
    now.value = Date.now();
    timer = window.setInterval(() => {
      now.value = Date.now();
    }, TICK_MS);
  }

  onScopeDispose(() => {
    subscribers -= 1;
    if (subscribers <= 0 && timer !== null) {
      window.clearInterval(timer);
      timer = null;
      subscribers = 0;
    }
  });

  return now;
}
