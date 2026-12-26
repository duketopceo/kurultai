/** When the search results list closes (pure; the shell supplies the DOM). */
import { isTextEntry } from './textEntry.ts';

export type ResultsEvent = 'type' | 'focus' | 'select' | 'outside' | 'escape' | 'view' | 'navigate' | 'palette';

/** Only typing in or returning to the search field opens the list. */
export function resultsOpenAfter(event: ResultsEvent): boolean {
  return event === 'type' || event === 'focus';
}

/**
 * Close an open list on a pointer press outside it, Escape anywhere, or hash
 * navigation. Capture phase, because the brain canvas stops pointer events from
 * bubbling. Escape outside a text field is consumed here, so it closes only the
 * list and not the panel behind it.
 */
export function watchDismiss(
  target: EventTarget,
  isInside: (node: unknown) => boolean,
  dismiss: (event: ResultsEvent) => void,
): () => void {
  const onPointer = (e: Event) => { if (!isInside(e.target)) dismiss('outside'); };
  const onKey = (e: Event) => {
    if ((e as KeyboardEvent).key !== 'Escape') return;
    dismiss('escape');
    if (!isTextEntry(e.target as { tagName?: string; type?: string } | null)) e.stopImmediatePropagation();
  };
  const onHash = () => dismiss('navigate');
  target.addEventListener('pointerdown', onPointer, { capture: true });
  target.addEventListener('keydown', onKey, { capture: true });
  target.addEventListener('hashchange', onHash);
  return () => {
    target.removeEventListener('pointerdown', onPointer, { capture: true });
    target.removeEventListener('keydown', onKey, { capture: true });
    target.removeEventListener('hashchange', onHash);
  };
}
