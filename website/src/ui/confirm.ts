/** Two-click confirm: the first press arms, a second press inside the window fires. */

export const CONFIRM_MS = 4000;

export interface Confirm {
  /** `true` when this press is the confirming one; otherwise `id` is now armed. */
  press(id: string): boolean;
  disarm(): void;
  armed(): string | null;
}

export function createConfirm(onChange: (armed: string | null) => void, ms = CONFIRM_MS): Confirm {
  let armed: string | null = null;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const set = (next: string | null) => {
    clearTimeout(timer);
    armed = next;
    if (next !== null) timer = setTimeout(() => set(null), ms);
    onChange(next);
  };
  return {
    press(id) {
      if (armed === id) {
        set(null);
        return true;
      }
      set(id);
      return false;
    },
    disarm() {
      if (armed !== null) set(null);
    },
    armed: () => armed,
  };
}
