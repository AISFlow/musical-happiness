/**
 * The shape of a journal's revise-and-resubmit (R&R) board, as data: the six
 * card properties it keeps (who asked, the item's code, how heavy it is,
 * where its answer stands, where the manuscript changed, who answers it),
 * the options of its three selects, and the order the items of a response
 * letter go in. A board's properties are found by name (Korean or English,
 * case and spacing aside) and type, never by id: so a board copied, or one
 * made before, is read the same.
 *
 * The names of a board made here are those of the reader's language
 * (`rnr-board.ts`); the names below are those it is recognised by.
 */
import type { PropertyTemplate, PropertyType } from './wire.ts';

/** The six properties of an R&R board, by what they are for. */
export type RnrRole = 'source' | 'code' | 'severity' | 'status' | 'location' | 'owner';

export const RNR_ROLES: readonly RnrRole[] = [
  'source',
  'code',
  'severity',
  'status',
  'location',
  'owner',
];

export const RNR_TYPES: Record<RnrRole, PropertyType> = {
  source: 'select',
  code: 'text',
  severity: 'select',
  status: 'select',
  location: 'text',
  owner: 'person',
};

/** The names each property is recognised by, in lower case. */
const ROLE_NAMES: Record<RnrRole, readonly string[]> = {
  source: ['심사자', '심사위원', 'source', 'reviewer', 'referee'],
  code: ['항목 번호', '항목번호', 'code', 'item code', 'item'],
  severity: ['구분', '중요도', 'severity'],
  status: ['대응 상태', '대응상태', 'response status', 'revision status'],
  location: ['원고 반영 위치', '반영 위치', 'manuscript location', 'location'],
  owner: ['담당자', 'owner', 'assignee'],
};

/** Who asked: the editor, the associate editor, three reviewers. */
export type RnrSource = 'editor' | 'associate' | 'reviewer1' | 'reviewer2' | 'reviewer3';
export const RNR_SOURCES: readonly RnrSource[] = [
  'editor',
  'associate',
  'reviewer1',
  'reviewer2',
  'reviewer3',
];
/** The options of the source select, the same in both languages. */
export const SOURCE_LABELS: Record<RnrSource, string> = {
  editor: 'Editor',
  associate: 'Associate Editor',
  reviewer1: 'Reviewer 1',
  reviewer2: 'Reviewer 2',
  reviewer3: 'Reviewer 3',
};
/** The start of the codes of a source's items: `E.1`, `AE.1`, `R1.1`. */
export const SOURCE_PREFIX: Record<RnrSource, string> = {
  editor: 'E',
  associate: 'AE',
  reviewer1: 'R1',
  reviewer2: 'R2',
  reviewer3: 'R3',
};

export type RnrSeverity = 'major' | 'minor' | 'editorial';
export const RNR_SEVERITIES: readonly RnrSeverity[] = ['major', 'minor', 'editorial'];
export const SEVERITY_LABELS: Record<RnrSeverity, string> = {
  major: 'Major',
  minor: 'Minor',
  editorial: 'Editorial',
};

/** Where an item's answer stands, from not begun to answered. */
export type RnrStage = 'todo' | 'analysis' | 'revised' | 'answered';
export const RNR_STAGES: readonly RnrStage[] = ['todo', 'analysis', 'revised', 'answered'];
/** The labels each stage is recognised by, in lower case. */
const STAGE_NAMES: Record<RnrStage, readonly string[]> = {
  todo: ['미착수', 'not started', 'to do', 'todo'],
  analysis: [
    '분석/추가분석',
    '분석',
    '추가분석',
    'analysis',
    'analysis/extra analysis',
    'in analysis',
    'analyzing',
  ],
  revised: ['원고 반영', '반영', 'revised', 'revised in manuscript'],
  answered: ['답변 완료', '완료', 'answered', 'responded', 'done'],
};

const folded = (text: string): string => text.normalize('NFC').trim().replace(/\s+/g, ' ');
const lower = (text: string): string => folded(text).toLowerCase();

/** What a property is named, as its role is read: " (R&R)" after it (`RNR_MARK`) left out. */
const roleName = (name: string): string => lower(name).replace(/\s*\(r&r\)$/, '');

/** What the studio puts after a property's name where the board has one of that name already. */
export const RNR_MARK = ' (R&R)';

/**
 * A select named only "Status" (an English R&R board's) is the items' stage
 * where its options name a stage no other board has (analysis, revised):
 * a board's own "To do / Done" status is not taken for it.
 */
function isStageSelect(property: PropertyTemplate): boolean {
  return (
    roleName(property.name) === 'status' &&
    property.options.some((option) => {
      const stage = stageOfLabel(option.label);
      return stage === 'analysis' || stage === 'revised';
    })
  );
}

/** The property of `role` among `properties`: of its type and one of its names. */
export function rnrProperty(
  properties: readonly PropertyTemplate[],
  role: RnrRole,
): PropertyTemplate | undefined {
  const names = ROLE_NAMES[role];
  const typed = properties.filter((property) => property.type === RNR_TYPES[role]);
  return (
    typed.find((property) => names.includes(roleName(property.name))) ??
    (role === 'status' ? typed.find(isStageSelect) : undefined)
  );
}

/** The R&R properties a board has, by role. */
export function rnrProperties(
  properties: readonly PropertyTemplate[],
): Partial<Record<RnrRole, PropertyTemplate>> {
  const found: Partial<Record<RnrRole, PropertyTemplate>> = {};
  for (const role of RNR_ROLES) {
    const property = rnrProperty(properties, role);
    if (property) found[role] = property;
  }
  return found;
}

/** Whether a board reads as an R&R board: it has a code and a source. */
export function isRnrBoard(properties: readonly PropertyTemplate[]): boolean {
  return (
    rnrProperty(properties, 'code') !== undefined && rnrProperty(properties, 'source') !== undefined
  );
}

/** The source an option's label names: "Reviewer 2", "심사위원 2", "심사자 B". */
export function sourceOfLabel(label: string): RnrSource | undefined {
  const text = lower(label);
  if (/^(?:associate|handling)\s+editor$|^ae$|담당\s*편집위원/.test(text)) return 'associate';
  if (/^(?:the\s+)?editor(?:-in-chief)?$|편집위원장|편집장|^편집위원회?$/.test(text))
    return 'editor';
  const reviewer = /^(?:reviewer|referee|심사위원|심사자)\s*#?\s*([1-3a-c가-다])$/.exec(text);
  const mark = reviewer?.[1];
  if (mark === undefined) return undefined;
  const index = '1a가'.includes(mark) ? 1 : '2b나'.includes(mark) ? 2 : 3;
  return `reviewer${index}` as RnrSource;
}

/** The severity an option's label names. */
export function severityOfLabel(label: string): RnrSeverity | undefined {
  const text = lower(label);
  if (text === 'major' || text === '주요' || text === '중대') return 'major';
  if (text === 'minor' || text === '경미' || text === '사소') return 'minor';
  if (text === 'editorial' || text === '편집' || text === '편집상') return 'editorial';
  return undefined;
}

/** The stage an option's label names. */
export function stageOfLabel(label: string): RnrStage | undefined {
  const text = lower(label).replace(/\s*\/\s*/g, '/');
  return RNR_STAGES.find((stage) => STAGE_NAMES[stage].includes(text));
}

/** The option of a select whose label reads as `wanted` by `read`. */
export function optionFor<T extends string>(
  property: PropertyTemplate | undefined,
  wanted: T,
  read: (label: string) => T | undefined,
): string | undefined {
  return property?.options.find((option) => read(option.label) === wanted)?.id;
}

/** The place of a source in a letter: the editor first, the third reviewer last, then the rest. */
export function sourceRank(source: RnrSource | undefined): number {
  return source === undefined ? RNR_SOURCES.length : RNR_SOURCES.indexOf(source);
}

/** A code in pieces: runs of digits as numbers, the rest as text. */
function pieces(code: string): (string | number)[] {
  return (
    folded(code)
      .toUpperCase()
      .match(/\d+|\D+/g) ?? []
  ).map((piece) => (/^\d/.test(piece) ? Number(piece) : piece));
}

/** Codes in their natural order: `R1.2` before `R1.10`, `E.1` before `E.2`; an empty code last. */
export function compareCodes(first: string, second: string): number {
  const [a, b] = [pieces(first), pieces(second)];
  if (a.length === 0 || b.length === 0) return b.length - a.length;
  for (let at = 0; at < Math.min(a.length, b.length); at += 1) {
    const [x, y] = [a[at], b[at]];
    if (x === y) continue;
    if (typeof x === 'number' && typeof y === 'number') return x - y;
    if (typeof x === 'number') return -1;
    if (typeof y === 'number') return 1;
    return String(x) < String(y) ? -1 : 1;
  }
  return a.length - b.length;
}

/** The number a code of `prefix` ends in (`R1.7` of `R1`: 7), if it is one. */
export function codeNumber(code: string, prefix: string): number | undefined {
  const match = /^([A-Z]+\d*)\.(\d+)$/.exec(folded(code).toUpperCase());
  return match?.[1] === prefix ? Number(match[2]) : undefined;
}
