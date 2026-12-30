/**
 * Full-screen assembled stories of the study planner for the Korean college entrance exam and
 * its online lectures, and of what else came with 2.0, each opened at what it is for.
 */
import type { Meta, StoryObj } from '@storybook/svelte';

import {
  chooseCards,
  inspectExport,
  openRecap,
  readsRecap,
  openTemplates,
  openTimeline,
  tryRules,
} from './flow-steps.ts';
import {
  STORY_BOARD_ID,
  STORY_CSAT_COURSE_ID,
  STORY_JOURNAL_ENTRY_IDS,
  STORY_JOURNAL_ID,
  STORY_TEAM_WS_ID,
  STORY_VIEW_IDS,
} from './ids.ts';
import {
  hideHeardLectures,
  openRedistribution,
  pasteSyllabus,
  readsPlan,
  readsRedistribution,
  readsSyllabus,
} from './planner-steps.ts';
import ScreenShell from './ScreenShell.svelte';
import { CSAT_PACE, keepLecturePace } from './seed-csat-course.ts';
import { shows, showsOver } from './wait.ts';

const workspaceId = STORY_TEAM_WS_ID;
const JOURNAL = {
  kind: 'journal',
  workspaceId,
  journalId: STORY_JOURNAL_ID,
  entryId: STORY_JOURNAL_ENTRY_IDS.today,
} as const;

const meta = {
  title: 'Screens/07 Study Planner & 2.0 Flows',
  component: ScreenShell,
  tags: ['screen'],
  parameters: { layout: 'fullscreen', controls: { disable: true } },
  args: {
    route: { kind: 'course', workspaceId, courseId: STORY_CSAT_COURSE_ID, courseTab: 'schedule' },
    workspaceId,
    extras: { csatCourse: true, workload: true },
  },
  beforeEach: () => keepLecturePace(STORY_CSAT_COURSE_ID, CSAT_PACE),
} satisfies Meta<typeof ScreenShell>;

export default meta;
type Story = StoryObj<typeof meta>;

/** Six days before the CSAT: the lectures left day by day at 1.4x, and where one was left off. */
export const CourseSchedulePlanner: Story = {
  args: { onReady: hideHeardLectures },
  play: readsPlan,
};

/** What dealing the lectures left out anew would change, told before it is pressed. */
export const CourseScheduleRedistribute: Story = {
  args: { onReady: openRedistribution },
  play: readsRedistribution,
};

/** A syllabus pasted as a lecture site lists it, read into chapters, lectures and lengths. */
export const CourseBulkLectureDialog: Story = {
  args: { onReady: pasteSyllabus },
  play: readsSyllabus,
};

/** The two weeks ahead day by day, and several cards chosen to be changed at once. */
export const MyWorkTriage: Story = {
  args: { route: { kind: 'my-work', workspaceId }, onReady: chooseCards },
  play: shows(['my-work-horizon', 'my-work-batch-count', 'my-work-list']),
};

/** The year of the catalog unfolded, its shelf narrowed by a region of it. */
export const CatalogRecap: Story = {
  args: { route: { kind: 'catalog', workspaceId }, onReady: openRecap },
  play: readsRecap,
};

/** The rules of a board tried on a card: each value before and after, with nothing written. */
export const BoardAutomationsDryRun: Story = {
  args: {
    route: {
      kind: 'board',
      workspaceId,
      boardId: STORY_BOARD_ID,
      viewId: STORY_VIEW_IDS.kanban,
    },
    onReady: tryRules,
  },
  play: showsOver([
    'automation-dry-run-said',
    '[data-effect="set"] [data-side="before"]',
    '[data-effect="set"] [data-side="after"]',
    '[data-effect="commented"]',
    '[data-verdict="disabled"]',
  ]),
};

/** A board of another tool read before it is brought in: how ready it is, and whose cards are whose. */
export const MigrationReadiness: Story = {
  args: { route: { kind: 'migrate', workspaceId }, onReady: inspectExport },
  play: shows(['migration-scorecard', 'migration-score-status', 'migration-author-row']),
};

/** The journal narrowed to its sealed entries that name one page. */
export const JournalFilterMatrix: Story = {
  args: { route: JOURNAL, onReady: openTimeline },
  play: shows([
    'journal-tag-filters',
    '[data-testid="journal-filter-sealed"][aria-pressed="true"]',
    '[data-testid="journal-reference-filter"][aria-pressed="true"]',
    'journal-timeline-seal-count',
  ]),
};

/** What a new entry may start from: the record of an experiment, among others. */
export const JournalTemplates: Story = {
  args: { route: JOURNAL, onReady: openTemplates },
  play: showsOver(['journal-template-dialog', 'journal-template']),
};
