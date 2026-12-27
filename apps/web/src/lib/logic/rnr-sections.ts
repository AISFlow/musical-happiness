/**
 * The sections of an R&R card's body: the referee's comment, the authors' response and the
 * change made to the manuscript, each under a heading that names it in Korean or English.
 * The studio reads the response letter by them (features/academic-rnr/body.ts), and the
 * library puts a quote of a paper into the response by them (features/library).
 */

export type SectionKind = 'comment' | 'response' | 'changes';

/** The headings a body is written with, in the language of the board. */
export type BodyHeadings = Record<SectionKind, string>;

export const HEADINGS_KO: BodyHeadings = {
  comment: '심사위원 코멘트',
  response: '저자 답변',
  changes: '원고 수정 발췌',
};
export const HEADINGS_EN: BodyHeadings = {
  comment: 'Referee Comment',
  response: 'Author Response',
  changes: 'Manuscript Changes',
};

/** What a heading says, read as the name of a section: lower case, without a colon or what is in brackets. */
function headingKey(value: string): string {
  return value
    .normalize('NFC')
    .toLowerCase()
    .replace(/\s*[([（【][^)\]）】]*[)\]）】]\s*/gu, ' ')
    .replace(/[:：.]\s*$/u, '')
    .replace(/\s+/g, ' ')
    .trim();
}

const SECTION_NAMES: Record<SectionKind, readonly string[]> = {
  comment: [
    '심사위원 코멘트',
    '심사위원 의견',
    '심사자 의견',
    '심사 의견',
    '심사자 코멘트',
    'referee comment',
    'referee comments',
    "referee's comment",
    'reviewer comment',
    'reviewer comments',
    "reviewer's comment",
    'comment',
    'original comment',
  ],
  response: [
    '저자 답변',
    '저자 응답',
    '답변',
    '답변 내용',
    'author response',
    "author's response",
    'authors’ response',
    "authors' response",
    'response',
    'our response',
    'reply',
  ],
  changes: [
    '원고 수정 발췌',
    '원고 수정 내용',
    '원고 수정',
    '수정 내용',
    '수정 사항',
    'manuscript changes',
    'changes in the manuscript',
    'changes to the manuscript',
    'changes in manuscript',
    'revised text',
    'revision',
  ],
};

/** The section a heading starts, if it names one. */
export function sectionNamed(value: string): SectionKind | undefined {
  const key = headingKey(value);
  return (Object.keys(SECTION_NAMES) as SectionKind[]).find((kind) =>
    SECTION_NAMES[kind].includes(key),
  );
}
