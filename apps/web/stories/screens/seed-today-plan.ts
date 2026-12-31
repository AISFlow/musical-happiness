/**
 * What this browser keeps for the hub of today: the plan of the day in blocks of time, and
 * a focus timer paused in the middle of a stretch. Written before the hub is there, as both
 * are read when it opens; the timer is paused, as the clock of a story stands still.
 */
import { writeStored } from '$lib/device-storage.ts';
import { FIRST_FOCUS, type FocusState } from '$lib/logic/pomodoro-timer.ts';
import { keptPlan, type TimeBlock } from '$lib/logic/today-time-blocks.ts';

import { STORY_NOW } from '../fixtures.ts';
import {
  STORY_BOARD_ID,
  STORY_CARD_IDS,
  STORY_COURSE_NODE_IDS,
  STORY_MEETING_ID,
  STORY_READER_ID,
  STORY_TEAM_WS_ID,
} from './ids.ts';

const MINUTE = 60_000;
const at = (hour: number, minute = 0): number => hour * 60 + minute;

const PLAN_KEY = `fvoci:day-plan:${STORY_READER_ID}:${STORY_TEAM_WS_ID}:2026-11-13`;
const FOCUS_KEY = `fvoci:focus:${STORY_READER_ID}`;

export const STORY_PLAN: readonly TimeBlock[] = [
  { kind: 'unit', refId: STORY_COURSE_NODE_IDS.unitTokio, startMin: at(9, 30), durationMin: 60 },
  { kind: 'card', refId: STORY_CARD_IDS.releaseChecklist, startMin: at(11), durationMin: 90 },
  { kind: 'meeting', refId: STORY_MEETING_ID, startMin: at(14), durationMin: 60 },
  { kind: 'card', refId: STORY_CARD_IDS.mobileDrawer, startMin: at(15, 30), durationMin: 45 },
];

const FOCUS: FocusState = {
  ...FIRST_FOCUS,
  status: 'paused',
  spentMs: 10 * MINUTE,
  pausedAt: STORY_NOW - 2 * MINUTE,
  focusesDone: 2,
  target: {
    kind: 'card',
    workspaceId: STORY_TEAM_WS_ID,
    containerId: STORY_BOARD_ID,
    refId: STORY_CARD_IDS.releaseChecklist,
  },
};

/** Keeps both, for the `keep` of a story's shell; what it gives back takes them away again. */
export function keepTodayPlan(): () => void {
  writeStored(PLAN_KEY, JSON.stringify(keptPlan(STORY_PLAN)));
  writeStored(FOCUS_KEY, JSON.stringify(FOCUS));
  return () => {
    writeStored(PLAN_KEY, null);
    writeStored(FOCUS_KEY, null);
  };
}
