/**
 * What a focus is in the time log: the kind and the target of its time entry.
 * An entry names a card, a unit, a board or a course; a routine is none of
 * them, so its title goes in the note.
 */
import { TIME_NOTE_MAX_CHARS, type TimeEntryKind } from './time.ts';
import type { FocusRecord } from './pomodoro-timer.ts';
import type { FocusTarget } from './today-plan-items.ts';

export interface FocusEntryRequest {
  readonly workspaceId?: string;
  readonly containerId?: string;
  readonly blockId?: string;
  readonly kind: TimeEntryKind;
  readonly note?: string;
}

/** The entry a focus on `target` runs; `title` is what the target is called now, if known. */
export function entryRequestOf(target: FocusTarget | null, title: string): FocusEntryRequest {
  if (!target) return { kind: 'other' };
  const { workspaceId, containerId, refId } = target;
  switch (target.kind) {
    case 'card':
      return { workspaceId, containerId, blockId: refId, kind: 'work' };
    case 'unit':
      return { workspaceId, containerId, blockId: refId, kind: 'study' };
    case 'meeting':
      return { workspaceId, containerId, kind: 'lecture' };
    case 'routine': {
      const note = Array.from(title.trim()).slice(0, TIME_NOTE_MAX_CHARS).join('');
      return { workspaceId, kind: 'other', ...(note ? { note } : {}) };
    }
  }
}

/** A record as an entry already over: its focused time, up to when it ended. */
export function pastEntryOf(
  record: FocusRecord,
  title: string,
): FocusEntryRequest & { readonly startedAt: number; readonly endedAt: number } {
  return {
    ...entryRequestOf(record.target, title),
    startedAt: record.endedAt - record.ms,
    endedAt: record.endedAt,
  };
}

/** The block a time entry of `target` names: a card or a unit alone is one. */
export const blockOf = (target: FocusTarget | null): string | undefined =>
  target?.kind === 'card' || target?.kind === 'unit' ? target.refId : undefined;
