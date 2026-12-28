/**
 * The list of the reader's work as a file they save, fetched when they ask for one: a CSV file
 * or an iCalendar file (logic/my-work-export.ts) of the cards it shows, in its order.
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import { csvBlob, csvText } from '$lib/logic/csv.ts';
import { workCalendar, workRows } from '$lib/logic/my-work-export.ts';
import type { WorkItem, WorkLens, WorkReader } from '$lib/logic/my-work.ts';
import { fileName, saveBlob } from '$lib/save.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

import { boardTitle, cardTitle, LENS_NAMES, WINDOW_NAMES } from './my-work-texts.ts';

export type WorkFormat = 'csv' | 'ics';

export interface WorkFile {
  readonly items: readonly WorkItem[];
  readonly reader: WorkReader;
  readonly lens: WorkLens;
  readonly hrefOf: (item: WorkItem) => string;
}

const boardOf = ({ on }: WorkItem): string => boardTitle(on.board.title);
const cardOf = ({ card }: WorkItem): string => cardTitle(card.title);

/** The rows, once everybody the cards are set to is known by name. */
async function csvOf(workspace: Workspace, { items, reader }: WorkFile): Promise<Blob> {
  await workspace.learnUsers(items.flatMap(({ assignees }) => assignees));
  const rows = workRows(items, reader, {
    headings: [
      m.my_work_board(),
      m.today_plan_kind_card(),
      m.my_work_by_status(),
      m.my_work_by_due(),
      m.my_work_csv_bucket(),
      m.my_work_csv_assignees(),
      m.my_work_csv_updated(),
    ],
    boardOf,
    cardOf,
    bucketOf: (window) => WINDOW_NAMES[window](),
    nameOf: (userId) => workspace.userName(userId) ?? m['centerPanel.unknown-user'](),
  });
  return csvBlob(csvText(rows));
}

function icsOf({ items, hrefOf }: WorkFile, name: string): Blob {
  const words = {
    name,
    boardOf,
    cardOf,
    hrefOf: (item: WorkItem) => new URL(hrefOf(item), location.href).href,
    about: ({ done, status }: WorkItem) => {
      const label = status?.label ?? (done ? m.my_work_lens_completed() : m.my_work_no_status());
      return `${m.my_work_by_status()}: ${label}`;
    },
  };
  return new Blob([workCalendar(items, words, Date.now())], {
    type: 'text/calendar;charset=utf-8',
  });
}

export async function saveWork(
  workspace: Workspace,
  format: WorkFormat,
  file: WorkFile,
): Promise<void> {
  const name = `${m.my_work_title()} - ${LENS_NAMES[file.lens]()}`;
  const blob = format === 'csv' ? await csvOf(workspace, file) : icsOf(file, name);
  saveBlob(blob, fileName(name, `.${format}`, 'my-work'));
}
