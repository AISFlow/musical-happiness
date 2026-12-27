/**
 * The focus timer as it is kept in the browser (a `FocusState` as it is), read
 * back: another version of the app, another tab or a person may have written it,
 * so every part is checked, and one that is not as it should be starts over.
 */
import type { FocusTarget } from './today-plan-items.ts';
import {
  FIRST_FOCUS,
  FOCUSES_BEFORE_LONG,
  LENGTH_LIMITS,
  MAX_RECORDS,
  type ClosingEntry,
  type FocusEntry,
  type FocusLengths,
  type FocusPhase,
  type FocusRecord,
  type FocusState,
} from './pomodoro-timer.ts';

type Fields = Readonly<Record<string, unknown>>;

const MAX_ID_LENGTH = 128;
/** The most a kept span of time may be: a week, far past the longest stretch. */
const MAX_SPAN_MS = 7 * 86_400_000;

const PHASES: readonly FocusPhase[] = ['focus', 'short', 'long'];
const TARGET_KINDS: readonly FocusTarget['kind'][] = ['card', 'unit', 'meeting', 'routine'];

const fieldsOf = (value: unknown): Fields | undefined =>
  typeof value === 'object' && value !== null && !Array.isArray(value)
    ? (value as Fields)
    : undefined;

const isId = (value: unknown): value is string =>
  typeof value === 'string' && value !== '' && value.length <= MAX_ID_LENGTH;

const isSpan = (value: unknown): value is number =>
  typeof value === 'number' && value >= 0 && value <= MAX_SPAN_MS;

/** How far one clock may be from another, either way. */
const isShift = (value: unknown): value is number =>
  typeof value === 'number' && isSpan(Math.abs(value));

const isMoment = (value: unknown): value is number =>
  typeof value === 'number' && Number.isFinite(value) && value >= 0;

/** Every entry of a kept list that reads as one, the last `most` of them. */
function listOf<T>(value: unknown, read: (one: unknown) => T | undefined, most: number): T[] {
  if (!Array.isArray(value)) return [];
  return value
    .slice(-most)
    .map((one: unknown) => read(one))
    .filter((one) => one !== undefined);
}

function readTarget(value: unknown): FocusTarget | null {
  const fields = fieldsOf(value);
  const kind = TARGET_KINDS.find((one) => one === fields?.kind);
  if (!fields || !kind || !isId(fields.workspaceId) || !isId(fields.refId)) return null;
  const containerId = isId(fields.containerId) ? fields.containerId : '';
  if (kind !== 'routine' && containerId === '') return null;
  return { kind, workspaceId: fields.workspaceId, containerId, refId: fields.refId };
}

function readLengths(value: unknown): FocusLengths {
  const fields = fieldsOf(value);
  const minutes = [fields?.focusMin, fields?.shortMin, fields?.longMin];
  const [focusMin, shortMin, longMin] = minutes.map((one) =>
    Number.isInteger(one) && Number(one) >= LENGTH_LIMITS.min && Number(one) <= LENGTH_LIMITS.max
      ? Number(one)
      : undefined,
  );
  if (focusMin === undefined || shortMin === undefined || longMin === undefined) {
    return FIRST_FOCUS.lengths;
  }
  return { focusMin, shortMin, longMin };
}

function readEntry(value: unknown): FocusEntry | null {
  const fields = fieldsOf(value);
  if (!fields || !isId(fields.id) || !isShift(fields.aheadMs)) return null;
  return { id: fields.id, aheadMs: fields.aheadMs };
}

function readClosing(value: unknown): ClosingEntry | undefined {
  const fields = fieldsOf(value);
  if (!fields || !isId(fields.entryId) || !isMoment(fields.from) || !isMoment(fields.to)) {
    return undefined;
  }
  const { entryId, from, to } = fields;
  return isSpan(to - from) ? { entryId, from, to, target: readTarget(fields.target) } : undefined;
}

function readSaving(value: unknown): FocusRecord['saving'] {
  const fields = fieldsOf(value);
  return isId(fields?.by) && isMoment(fields.at) ? { by: fields.by, at: fields.at } : null;
}

function readRecord(value: unknown): FocusRecord | undefined {
  const fields = fieldsOf(value);
  if (!fields || !isId(fields.id) || !isMoment(fields.endedAt) || !isSpan(fields.ms)) {
    return undefined;
  }
  const { id, endedAt, ms } = fields;
  return { id, endedAt, ms, target: readTarget(fields.target), saving: readSaving(fields.saving) };
}

function readEnded(value: unknown): FocusState['ended'] {
  const fields = fieldsOf(value);
  const phase = PHASES.find((one) => one === fields?.phase);
  return phase && isMoment(fields?.at) ? { phase, at: fields.at } : null;
}

/** What the timer is while it stands still, running or paused; idle where the parts disagree. */
function readRun(
  fields: Fields,
): Pick<FocusState, 'status' | 'spentMs' | 'loggedMs' | 'runningSince' | 'pausedAt' | 'entry'> {
  const spentMs = isSpan(fields.spentMs) ? fields.spentMs : 0;
  const loggedMs = isSpan(fields.loggedMs) ? Math.min(fields.loggedMs, spentMs) : 0;
  const pausedAt = isMoment(fields.pausedAt) ? fields.pausedAt : null;
  if (fields.status === 'running' && isMoment(fields.runningSince)) {
    const { runningSince } = fields;
    const entry = readEntry(fields.entry);
    return { status: 'running', spentMs, loggedMs, runningSince, pausedAt, entry };
  }
  const paused = fields.status === 'paused';
  return {
    status: paused ? 'paused' : 'idle',
    spentMs: paused ? spentMs : 0,
    loggedMs: paused ? loggedMs : 0,
    runningSince: null,
    pausedAt: paused ? pausedAt : null,
    entry: null,
  };
}

export function readFocus(kept: unknown): FocusState {
  const fields = fieldsOf(kept);
  const phase = PHASES.find((one) => one === fields?.phase);
  if (!fields || !phase) return FIRST_FOCUS;
  const { focusesDone } = fields;
  return {
    ...readRun(fields),
    phase,
    lengths: readLengths(fields.lengths),
    focusesDone:
      Number.isInteger(focusesDone) && Number(focusesDone) >= 0
        ? Math.min(Number(focusesDone), FOCUSES_BEFORE_LONG)
        : 0,
    target: readTarget(fields.target),
    tracks: fields.tracks === true,
    closing: listOf(fields.closing, readClosing, MAX_RECORDS),
    records: listOf(fields.records, readRecord, MAX_RECORDS),
    ended: readEnded(fields.ended),
  };
}
