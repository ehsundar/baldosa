/**
 * What a field shows when it is left can move the page, and people often leave a field by pressing a button: the
 * button must still be there when they let go. So such a change waits until the press is over.
 */
let pressed = false;

if (typeof window !== 'undefined') {
  const set = (on: boolean) => () => {
    pressed = on;
  };
  window.addEventListener('pointerdown', set(true), true);
  window.addEventListener('pointerup', set(false), true);
  window.addEventListener('pointercancel', set(false), true);
}

/** Runs `change` once nothing is being pressed, after the click that a press ends in. */
export function afterPress(change: () => void): void {
  const run = () => setTimeout(change);
  if (!pressed) {
    run();
    return;
  }
  const over = () => {
    window.removeEventListener('pointerup', over);
    window.removeEventListener('pointercancel', over);
    run();
  };
  window.addEventListener('pointerup', over);
  window.addEventListener('pointercancel', over);
}
