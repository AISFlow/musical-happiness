/**
 * The structures an entry of a journal can start from: an experiment, a day of research, what
 * a source says, a decision. Each is headings with a blank under every one, in the shape what
 * goes there usually has. The headings' words are the caller's.
 */
import type { BodyNode } from './body-nodes.ts';

/** What waits under a heading to be written in: a paragraph, or the first item of a list. */
type Blank = 'text' | 'points' | 'steps' | 'tasks';

const SECTIONS = {
  experiment: {
    objective: 'text',
    hypothesis: 'text',
    method: 'steps',
    observations: 'points',
    conclusion: 'text',
  },
  log: { focus: 'text', progress: 'points', blockers: 'points', next_steps: 'tasks' },
  literature: { source: 'text', key_claims: 'points', evidence: 'points', relevance: 'text' },
  decision: { context: 'text', options: 'points', decision: 'text', consequences: 'points' },
} as const satisfies Record<string, Record<string, Blank>>;

export type JournalTemplate = keyof typeof SECTIONS;
type SectionsOf<T> = T extends unknown ? keyof T : never;
export type JournalSection = SectionsOf<(typeof SECTIONS)[JournalTemplate]>;

/** In the order they are offered. */
export const JOURNAL_TEMPLATES: readonly JournalTemplate[] = [
  'experiment',
  'log',
  'literature',
  'decision',
];

const blanksOf = (template: JournalTemplate): [JournalSection, Blank][] =>
  Object.entries(SECTIONS[template]) as [JournalSection, Blank][];

export const sectionsOf = (template: JournalTemplate): JournalSection[] =>
  blanksOf(template).map(([section]) => section);

function blankOf(blank: Blank): BodyNode {
  const line: BodyNode = { type: 'paragraph' };
  switch (blank) {
    case 'text':
      return line;
    case 'points':
      return { type: 'bulletList', content: [{ type: 'listItem', content: [line] }] };
    case 'steps':
      return { type: 'orderedList', content: [{ type: 'listItem', content: [line] }] };
    case 'tasks':
      return {
        type: 'taskList',
        content: [{ type: 'taskItem', attrs: { checked: false }, content: [line] }],
      };
  }
}

/** The blocks of a template, its headings in the words `headingOf` has for them. */
export function templateBlocks(
  template: JournalTemplate,
  headingOf: (section: JournalSection) => string,
): BodyNode[] {
  return blanksOf(template).flatMap(([section, blank]) => [
    {
      type: 'heading',
      attrs: { level: 2 },
      content: [{ type: 'text', text: headingOf(section) }],
    },
    blankOf(blank),
  ]);
}
