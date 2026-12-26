/**
 * The blocks of a day's plan on the hub of today: what the reader means to do,
 * from when and for how long, on a grid of a quarter of an hour between 06:00
 * and 23:00 on the reader's clock. Minutes count from midnight.
 *
 * A block names what it is of (`kind`, `refId`), never what that is called: a
 * plan is kept in the browser, and a title there would outlive the reader's
 * right to read it. The screen names a block from what today's list says now.
 */

export type PlanKind = 'card' | 'unit' | 'review' | 'meeting' | 'routine';

const PLAN_KINDS: readonly PlanKind[] = ['card', 'unit', 'review', 'meeting', 'routine'];

export interface TimeBlock {
  readonly kind: PlanKind;
  readonly refId: string;
  readonly startMin: number;
  readonly durationMin: number;
}

/** 06:00, where the day of a plan starts. */
export const DAY_START_MIN = 6 * 60;
/** 23:00, where it ends. */
export const DAY_END_MIN = 23 * 60;
/** A start and a length are whole steps. */
export const STEP_MIN = 15;
/** The longest block. */
export const MAX_DURATION_MIN = 8 * 60;
/** The most blocks a day holds. */
export const MAX_BLOCKS = 48;
/** The longest identifier a kept block may have. */
const MAX_ID_LENGTH = 128;

export type DayPart = 'morning' | 'afternoon' | 'evening';

export const DAY_PARTS: readonly {
  readonly part: DayPart;
  readonly from: number;
  readonly to: number;
}[] = [
  { part: 'morning', from: DAY_START_MIN, to: 12 * 60 },
  { part: 'afternoon', from: 12 * 60, to: 18 * 60 },
  { part: 'evening', from: 18 * 60, to: DAY_END_MIN },
];

/** What tells a block from another: each thing is planned once a day. */
export const blockKey = ({ kind, refId }: Pick<TimeBlock, 'kind' | 'refId'>): string =>
  `${kind}:${refId}`;

export const endOf = (block: TimeBlock): number => block.startMin + block.durationMin;

const toStep = (minutes: number): number => Math.round(minutes / STEP_MIN) * STEP_MIN;

const clamp = (value: number, low: number, high: number): number =>
  Math.min(high, Math.max(low, value));

/** `block` on the grid and inside the day: too long is cut, too late is moved earlier. */
function fitted(block: TimeBlock): TimeBlock {
  const durationMin = clamp(toStep(block.durationMin), STEP_MIN, MAX_DURATION_MIN);
  const startMin = clamp(toStep(block.startMin), DAY_START_MIN, DAY_END_MIN - durationMin);
  return { kind: block.kind, refId: block.refId, startMin, durationMin };
}

const inOrder = (blocks: readonly TimeBlock[]): TimeBlock[] =>
  blocks.toSorted(
    (a, b) =>
      a.startMin - b.startMin || a.durationMin - b.durationMin || (a.refId < b.refId ? -1 : 1),
  );

/** `blocks` with `block` put in, in place of the one of the same thing; as they are when full. */
export function placeBlock(blocks: readonly TimeBlock[], block: TimeBlock): readonly TimeBlock[] {
  const key = blockKey(block);
  const others = blocks.filter((one) => blockKey(one) !== key);
  if (others.length >= MAX_BLOCKS) return blocks;
  return inOrder([...others, fitted(block)]);
}

export function removeBlock(blocks: readonly TimeBlock[], key: string): readonly TimeBlock[] {
  return blocks.filter((one) => blockKey(one) !== key);
}

/** `blocks` with one starting at another time, or lasting longer or shorter. */
export function changeBlock(
  blocks: readonly TimeBlock[],
  key: string,
  change: { readonly startMin?: number; readonly durationMin?: number },
): readonly TimeBlock[] {
  const block = blocks.find((one) => blockKey(one) === key);
  return block ? placeBlock(blocks, { ...block, ...change }) : blocks;
}

/**
 * The first start at `fromMin` or later where `durationMin` minutes are free, before `untilMin`;
 * undefined where nothing that long is left.
 */
export function freeStart(
  blocks: readonly TimeBlock[],
  durationMin: number,
  fromMin: number,
  untilMin = DAY_END_MIN,
): number | undefined {
  let start = Math.max(DAY_START_MIN, Math.ceil(fromMin / STEP_MIN) * STEP_MIN);
  for (const block of inOrder(blocks)) {
    if (block.startMin >= start + durationMin) break;
    start = Math.max(start, endOf(block));
  }
  return start + durationMin <= Math.min(untilMin, DAY_END_MIN) ? start : undefined;
}

/**
 * `blocks` with one changing places with the one before it (`-1`) or after it (`1`): the two
 * keep the time they take up together, so that nothing else of the day moves. The same
 * `blocks` where the day has no room for it: at its end two may both have to start at once.
 */
export function swapBlock(
  blocks: readonly TimeBlock[],
  key: string,
  direction: -1 | 1,
): readonly TimeBlock[] {
  const ordered = inOrder(blocks);
  const at = ordered.findIndex((one) => blockKey(one) === key);
  const first = ordered[direction === -1 ? at - 1 : at];
  const second = ordered[direction === -1 ? at : at + 1];
  if (at === -1 || !first || !second) return blocks;
  const span = Math.max(endOf(first), endOf(second));
  const others = ordered.filter((one) => one !== first && one !== second);
  const later = Math.max(first.startMin + second.durationMin, span - first.durationMin);
  const swapped = inOrder([
    ...others,
    fitted({ ...second, startMin: first.startMin }),
    fitted({ ...first, startMin: later }),
  ]);
  const now = swapped.findIndex((one) => blockKey(one) === key);
  return Math.sign(now - at) === direction ? swapped : blocks;
}

/** The blocks each block shares time with, by `blockKey`; one that shares none is left out. */
export function overlapsOf(
  blocks: readonly TimeBlock[],
): ReadonlyMap<string, readonly TimeBlock[]> {
  const found = new Map<string, readonly TimeBlock[]>();
  for (const block of blocks) {
    const over = blocks.filter(
      (other) => other !== block && other.startMin < endOf(block) && block.startMin < endOf(other),
    );
    if (over.length > 0) found.set(blockKey(block), over);
  }
  return found;
}

export interface DayTotals {
  /** Minutes of every block of the day. */
  readonly plannedMin: number;
  /** Minutes of the blocks that are still to come, the rest of one under way with them. */
  readonly aheadMin: number;
  /** Minutes left of the day of the plan. */
  readonly remainingMin: number;
  /** Minutes planned past what is left: more than nothing where blocks overlap too much. */
  readonly overMin: number;
}

export function dayTotals(blocks: readonly TimeBlock[], nowMin: number): DayTotals {
  const now = clamp(nowMin, DAY_START_MIN, DAY_END_MIN);
  const plannedMin = blocks.reduce((sum, block) => sum + block.durationMin, 0);
  const aheadMin = blocks.reduce(
    (sum, block) => sum + Math.max(0, endOf(block) - Math.max(now, block.startMin)),
    0,
  );
  const remainingMin = DAY_END_MIN - now;
  return { plannedMin, aheadMin, remainingMin, overMin: Math.max(0, aheadMin - remainingMin) };
}

export const dayPartOf = (startMin: number): DayPart =>
  DAY_PARTS.findLast(({ from }) => startMin >= from)?.part ?? 'morning';

/** What is kept of a plan, for `readPlan` to read back: what each block names, and no title. */
export const keptPlan = (
  blocks: readonly TimeBlock[],
): { readonly blocks: readonly TimeBlock[] } => ({
  blocks: blocks.map(({ kind, refId, startMin, durationMin }) => ({
    kind,
    refId,
    startMin,
    durationMin,
  })),
});

function readBlock(value: unknown): TimeBlock | undefined {
  if (typeof value !== 'object' || value === null) return undefined;
  const { kind, refId, startMin, durationMin } = value as Record<string, unknown>;
  const known = PLAN_KINDS.find((one) => one === kind);
  if (!known || typeof refId !== 'string' || refId === '' || refId.length > MAX_ID_LENGTH) {
    return undefined;
  }
  if (typeof startMin !== 'number' || typeof durationMin !== 'number') return undefined;
  if (!Number.isFinite(startMin) || !Number.isFinite(durationMin)) return undefined;
  return fitted({ kind: known, refId, startMin, durationMin });
}

/** The blocks of what was kept: whatever is no block is left out, and no more than a day holds. */
export function readPlan(kept: unknown): readonly TimeBlock[] {
  if (typeof kept !== 'object' || kept === null) return [];
  const { blocks } = kept as Record<string, unknown>;
  if (!Array.isArray(blocks)) return [];
  return blocks.slice(0, MAX_BLOCKS).reduce<readonly TimeBlock[]>((plan, one: unknown) => {
    const block = readBlock(one);
    return block ? placeBlock(plan, block) : plan;
  }, []);
}
