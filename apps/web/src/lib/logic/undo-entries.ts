/**
 * The steps of an undo history in the order they were made (`UndoManager`), as its changes
 * rearrange them: which one a gesture goes on in, one that changed nothing taken out, one
 * that failed halfway split. The last two change `entries` in place.
 */
import { replaceCut, type Entry, type Gesture, type Step } from './undo-parts.ts';

/**
 * The step a gesture's next change joins: its own, unless a change of the
 * person was made after it (a step of another gesture that has changed
 * nothing yet is none). That change came between: the rest of the gesture
 * is a new change after it, so that undo and redo go in the order the
 * changes were made, and it drops the undos and redos waiting as a new
 * change does (asked of the steps in another order, carried out over it
 * they would write values that never were).
 */
export function joinedBy(entries: readonly Entry[], gesture: Gesture): Entry | undefined {
  const { entry } = gesture;
  const at = entry ? entries.indexOf(entry) : -1;
  if (at === -1) return entry;
  const between = entries.slice(at + 1);
  return between.some((other) => other.steps.length > 0 || !other.gesture) ? undefined : entry;
}

/**
 * A step left without changes (all refused, or a gesture that changed
 * nothing) leaves the history. When it is still the last step, what could
 * be redone before it was made comes back. Says whether it left.
 */
export function takeOutEmpty(entries: Entry[], entry: Entry): boolean {
  if (entry.steps.length > 0 || entry.gesture) return false;
  const at = entries.indexOf(entry);
  if (at === -1) return false;
  entries.splice(at, 1);
  // What it cut comes back once nothing made after it stays: the step after it keeps it until then.
  const next = entries[at];
  if (!next) entries.push(...entry.cut.filter((other) => other.steps.length > 0));
  else if (next.cut.length === 0) next.cut = entry.cut;
  return true;
}

/**
 * An undo or redo of `entry` failed with its first `done` changes in force
 * and the rest not. The step is split there and the history made to say
 * what is in force. `asked` is the last step to be in force once all asked
 * for is done. Says what became of it: `split` where the undos and redos
 * asked for after it no longer hold, `replaced` where they do (the step was
 * undone and a newer change has taken its place), `gone` with no change.
 */
export function splitFailed(
  entries: Entry[],
  entry: Entry,
  done: number,
  asked: number,
): 'split' | 'replaced' | 'gone' {
  const piece = (steps: Step[], inForce: boolean): Entry => ({
    ...entry,
    steps,
    inForce,
    reservedAt: undefined,
    hidden: [],
    making: new Set(),
    carrying: undefined,
    gesture: undefined,
    cut: [],
  });
  const inForce = piece(entry.steps.slice(0, done), true);
  const notInForce = piece(entry.steps.slice(done), false);
  const at = entries.indexOf(entry);
  if (at === -1) {
    // A change made while it was undone took its place (perhaps in what it cut in
    // turn): what is still in force goes before the step of the history that holds it.
    if (inForce.steps.length === 0) return 'gone';
    const rest = notInForce.steps.length > 0 ? notInForce : undefined;
    const host = entries.findIndex((other) => replaceCut(other, entry, rest));
    if (host === -1) return 'gone';
    entries.splice(host, 0, inForce);
    // Undos asked for down to the newer change still hold; one asked for below it did not
    // know that this step stays.
    return asked >= host - 1 ? 'replaced' : 'split';
  }
  const last = entries.map((other) => other.inForce && other.steps.length > 0).lastIndexOf(true);
  if (last > at) {
    // A change made while it was redone comes after it: what is not in force is gone.
    entries.splice(at, 1, ...(inForce.steps.length > 0 ? [inForce] : []));
  } else {
    const pieces = [inForce, notInForce].filter((piece) => piece.steps.length > 0);
    entries.splice(at, 1, ...pieces);
  }
  return 'split';
}
