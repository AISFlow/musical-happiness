/**
 * The log of a rule as its reader narrows it and takes it along: the runs that
 * did something apart from those that did not, and a Markdown summary of the
 * runs shown (what the rule is, how many runs ended how, a table of them) to
 * paste where somebody asks why a card changed, or did not. What people typed
 * is text there, never markup (`markdownTable`).
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import { displayDateTime, type DisplayContext } from '$lib/logic/format.ts';
import { markdownTable } from '$lib/logic/table-export.ts';
import { markdownText } from '$lib/logic/view-markdown.ts';
import type { Automation, AutomationRun } from '$lib/state/board-automation-types.ts';

import { effectText, ruleSummary, type Names } from './rule-draft.ts';
import { OUTCOME_NAMES, REASON_NAMES } from './texts.ts';

/** The runs shown: all, those that did something, or those that were skipped or paused the rule. */
export type RunFilter = 'all' | 'acted' | 'refused';
export const RUN_FILTERS: readonly RunFilter[] = ['all', 'acted', 'refused'];

export const FILTER_NAMES: Record<RunFilter, () => string> = {
  all: m.automations_runs_all,
  acted: m.automations_runs_acted,
  refused: m.automations_runs_refused,
};

export const runsOf = (runs: readonly AutomationRun[], filter: RunFilter): AutomationRun[] =>
  runs.filter((run) => filter === 'all' || (run.outcome === 'applied') === (filter === 'acted'));

export interface RunLogInput {
  rule: Automation;
  /** The runs shown, as `filter` left them. */
  runs: readonly AutomationRun[];
  filter: RunFilter;
  names: Names;
  context: DisplayContext;
  cardName: (cardId: string) => string;
}

/** The runs shown as a Markdown document, ending with a newline. */
export function runLogMarkdown(input: RunLogInput): string {
  const { rule, runs, filter, names, context, cardName } = input;
  const summary = ruleSummary(rule, names);
  const item = (label: string, value: string): string => `- ${label}: ${markdownText(value, ' ')}`;
  const lines = [
    item(m.automation_when(), summary.when),
    item(m.automation_if(), summary.if),
    item(m.automation_then(), summary.then),
    item(m.automations_runs_filter(), `${FILTER_NAMES[filter]()} (${String(runs.length)})`),
  ];
  const rows = runs.map((run) => [
    displayDateTime(run.createdAt, context),
    OUTCOME_NAMES[run.outcome](),
    cardName(run.cardId),
    [
      ...run.effects.map((effect) => effectText(effect, names)),
      ...(run.reason ? [REASON_NAMES[run.reason]()] : []),
    ].join('\n'),
  ]);
  const headers = [
    m.automations_runs_time({ zone: context.timeZone }),
    m.automations_runs_result(),
    m.automation_dry_run_card(),
    m.automations_runs_effects(),
  ];
  const parts = [
    `# ${markdownText(m.automation_runs({ name: rule.name }), ' ')}`,
    lines.join('\n'),
    ...(rows.length > 0 ? [markdownTable([headers, ...rows])] : []),
  ];
  return `${parts.join('\n\n')}\n`;
}
