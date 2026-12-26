/**
 * The mentions of a page in a body, and the references put in the place of
 * them (logic/wiki-mentions.ts): only in text that is read as text, only
 * where the name stands on its own, and with nothing else changed.
 */
import { describe, expect, it } from 'vitest';

import type { BodyMark, BodyNode } from '$lib/logic/body-nodes.ts';
import {
  linkMentions,
  MENTIONS_MAX,
  mentionsIn,
  referencesIn,
  serverLinks,
} from '$lib/logic/wiki-mentions.ts';

const ID = '01930000-0000-7000-8000-00000000b001';

const mark = (type: string, attrs?: BodyMark['attrs']): BodyMark =>
  attrs ? { type, attrs } : { type };
const t = (text: string, ...marks: BodyMark[]): BodyNode =>
  marks.length > 0 ? { type: 'text', text, marks } : { type: 'text', text };
const p = (...content: BodyNode[]): BodyNode => ({ type: 'paragraph', content });
const doc = (...content: BodyNode[]): BodyNode => ({ type: 'doc', content });
const reference = (id = ID): BodyNode => ({ type: 'reference', attrs: { id } });

/** What `linkMentions` makes of all the mentions of `Plan`, and how many. */
const linkAll = (body: BodyNode, name = 'Plan') => linkMentions(body, name, ID, 'all');

describe('linking the mentions of a page', () => {
  it('puts one reference in the place of the first, and of each when all are linked', () => {
    const body = doc(p(t('The plan is a Plan.')), p(t('No plan yet')));
    expect(linkMentions(body, 'Plan', ID, 0)).toEqual({
      linked: 1,
      body: doc(p(t('The '), reference(), t(' is a Plan.')), p(t('No plan yet'))),
    });
    expect(linkMentions(body, 'Plan', ID, 2)).toEqual({
      linked: 1,
      body: doc(p(t('The plan is a Plan.')), p(t('No '), reference(), t(' yet'))),
    });
    expect(linkMentions(body, 'Plan', ID, 3)).toEqual({ linked: 0, body });
    expect(linkAll(body)).toEqual({
      linked: 3,
      body: doc(
        p(t('The '), reference(), t(' is a '), reference(), t('.')),
        p(t('No '), reference(), t(' yet')),
      ),
    });
  });

  it('leaves code blocks, inline code, links and references as they are', () => {
    const code: BodyNode = { type: 'codeBlock', content: [t('const Plan = plan;')] };
    const body = doc(
      code,
      p(t('Plan', mark('code')), t(' and '), t('Plan', mark('link', { href: 'https://a.test' }))),
      p(reference('other'), t(' only')),
    );
    const linked = linkAll(body);
    expect(linked.linked).toBe(0);
    expect(linked.body).toBe(body);
  });

  it('links the plain mention beside code and links, and nothing of them', () => {
    const code: BodyNode = { type: 'codeBlock', content: [t('Plan')] };
    const kept = [t('Plan', mark('code')), t(' or ')];
    const { body, linked } = linkAll(doc(code, p(...kept, t('Plan'))));
    expect(linked).toBe(1);
    expect(body).toEqual(doc(code, p(...kept, reference())));
  });

  it.each([
    'Planet',
    'roadPlan',
    'Plan_v2',
    'my_Plan',
    'Plan2',
    '2Plan',
    'Planété',
    'éPlan',
    'Plan\u0301',
  ])('leaves %s, a longer name, as it is', (word) => {
    const body = doc(p(t(`See ${word} here`)));
    expect(linkAll(body)).toEqual({ body, linked: 0 });
  });

  it.each([
    ['계획', '사업계획을 세우고'],
    ['계획', '계획서와 계획표'],
    ['일', '생일과 매일'],
    // What looks like a particle and ends another word, or does not follow such a syllable.
    ['회', '회의 결과'],
    ['일', '일과 후'],
    ['가', '가을 하늘'],
    ['나라', '나라은 나라을'],
    ['계획', '계획는 계획가'],
    ['경인', '경인로 3가'],
    ['경기', '경기도와 경기도 수원'],
    ['만족', '만족도 조사'],
    ['План', 'Планета и Генплан'],
    ['Σχέδιο', 'Σχέδιου'],
    ['計画', '事業計画を'],
    ['Plan', '신규Plan과 Plan서버'],
  ])('leaves %s in “%s”, a part of longer words in any script', (name, text) => {
    const body = doc(p(t(text)));
    expect(linkAll(body, name)).toEqual({ body, linked: 0 });
  });

  it('links a name in any script that stands on its own, with the particle after it kept', () => {
    const linked = (text: string, name: string) => linkAll(doc(p(t(text))), name).body;
    expect(linked('사업계획과 계획은, 계획에서는', '계획')).toEqual(
      doc(p(t('사업계획과 '), reference(), t('은, '), reference(), t('에서는'))),
    );
    expect(linked('생일 매일 일을 한다', '일')).toEqual(
      doc(p(t('생일 매일 '), reference(), t('을 한다'))),
    );
    expect(linked('회의를 하고 서울로, 서울에도', '서울')).toEqual(
      doc(p(t('회의를 하고 '), reference(), t('로, '), reference(), t('에도'))),
    );
    expect(linked('Планета и План.', 'План')).toEqual(doc(p(t('Планета и '), reference(), t('.'))));
  });

  it.each([
    'plan.ts',
    'src/plan/x',
    'src/plan',
    'plan/',
    String.raw`C:\plan`,
    './plan',
    '.plan',
    'plan-v2.ts',
    'src/my-plan',
    'https://a.test/#plan',
    'plan@a.test',
    '@plan',
    'v1.plan을',
  ])('leaves %s, a file name or an address, as it is', (word) => {
    const body = doc(p(t(`See (${word}), and ${word}`)));
    expect(linkAll(body)).toEqual({ body, linked: 0 });
  });

  it.each([
    ['.NET', 'ASP.NET Core, VB.NET와'],
    ['.env', 'prod.env'],
    ['C++', 'C++11, C++17과 libC++'],
    ['C#', 'C#10'],
    ['C', 'C++와 C#, C++11'],
    ['F', 'F#에서'],
    ['(안)', '계획(안)'],
  ])('leaves %s in “%s”, where a sign is of the name or of what goes on', (name, text) => {
    const body = doc(p(t(text)));
    expect(linkAll(body, name)).toEqual({ body, linked: 0 });
    expect(serverLinks(body, name).safe).toBe(false);
  });

  it.each([
    ['.NET', 'ASP.NET or ', '.'],
    ['C++', 'C++11 and ', '를 쓴다'],
    ['C#', 'C#10 and (', ')'],
    ['C', 'C++, C# and ', ' + #1'],
    ['계획(안)', '사업계획(안)과 ', '을 보라'],
  ])('links %s where it stands on its own', (name, before, after) => {
    expect(linkAll(doc(p(t(before + name + after))), name).body).toEqual(
      doc(p(t(before), reference(), t(after))),
    );
  });

  it('links a name at the end of a sentence, after an ellipsis and beside an address', () => {
    const body = doc(p(t('A Plan. So...Plan, a.b/c (Plan) or Plan...')));
    expect(linkAll(body).linked).toBe(4);
  });

  it('links a page called as a file is, but not in a longer path', () => {
    const { body, linked } = linkAll(doc(p(t('See plan.ts, not src/plan.ts'))), 'plan.ts');
    expect(linked).toBe(1);
    expect(body).toEqual(doc(p(t('See '), reference(), t(', not src/plan.ts'))));
  });

  it('leaves a word whose other half is code or a link', () => {
    const body = doc(
      p(t('plan'), t('ner', mark('code')), t(' and '), t('plan'), t('s', mark('link'))),
    );
    expect(linkAll(body).linked).toBe(0);
  });

  it('links a name before punctuation, a hyphen and a Hangul particle', () => {
    expect(linkAll(doc(p(t('(Plan), Plan-B, Plan을')))).body).toEqual(
      doc(p(t('('), reference(), t('), '), reference(), t('-B, '), reference(), t('을'))),
    );
    expect(linkAll(doc(p(t('도로계획을 보라'))), '도로계획').body).toEqual(
      doc(p(reference(), t('을 보라'))),
    );
  });

  it('keeps the marks of what is left of a text, and makes one reference of a name over two', () => {
    const bold = mark('bold');
    const { body, linked } = linkAll(doc(p(t('A big road ', bold), t('plan is'))), 'Road plan');
    expect(linked).toBe(1);
    expect(body).toEqual(doc(p(t('A big ', bold), reference(), t(' is'))));
  });

  it('leaves a name that a comment or a suggestion is about', () => {
    const body = doc(
      p(t('The '), t('Plan', mark('inlineComment', { id: 'c1' })), t(' and ')),
      p(t('Plan', mark('suggestionDelete')), t(' '), t('Plan', mark('suggestionInsert'))),
    );
    expect(linkAll(body).linked).toBe(0);
    expect(mentionsIn(body, 'Plan').map((each) => each.safe)).toEqual([false, false, false]);
  });

  it('makes a reference of a link by title that waits for the page, its shown name with it', () => {
    const { body, linked } = linkAll(doc(p(t('See [[plan|the plan]] and [[Other plan]]'))));
    expect(linked).toBe(1);
    expect(body).toEqual(doc(p(t('See '), reference(), t(' and [[Other plan]]'))));
  });

  const code = t('example', mark('code'));
  const link = t('example', mark('link', { href: 'https://a.test' }));
  const formula: BodyNode = { type: 'inlineMath', attrs: { latex: 'x' } };
  const commented = t('example', mark('inlineComment', { threadId: 'c1' }));
  const suggested = t('example', mark('suggestionInsert'));

  it.each([
    ['inline code', '#', code],
    ['inline code', '|', code],
    ['a link', '#', link],
    ['a link', '|', link],
    ['a formula', '|', formula],
    ['a reference', '|', reference('other')],
    ['a comment', '|', commented],
    ['a suggestion', '#', suggested],
  ])('loses no %s that stands in a [[Plan%s…]]', (_what, sign, held) => {
    const rest = [t(`Plan, [[Plan${sign}`), held, t(']] after.')];
    const { body, linked } = linkAll(doc(p(...rest)));
    expect(linked).toBe(1);
    expect(body).toEqual(doc(p(reference(), t(`, [[Plan${sign}`), held, t(']] after.'))));
  });

  it('makes one reference of a waiting link over plain texts of other marks', () => {
    const body = doc(p(t('See [['), t('Pl', mark('bold')), t('an]] now')));
    expect(linkAll(body).body).toEqual(doc(p(t('See '), reference(), t(' now'))));
  });

  it('tells the words around a mention past code as they are', () => {
    const [mention] = mentionsIn(doc(p(t('Run '), code, t(' for the Plan now'))), 'Plan');
    expect(mention?.context).toEqual({
      before: 'Run example for the ',
      matched: 'Plan',
      after: ' now',
    });
  });

  it('reads on around a line break and an image, and no name over one', () => {
    const image: BodyNode = { type: 'inlineMath', attrs: { latex: 'x' } };
    const body = doc(p(t('Road'), { type: 'hardBreak' }, t('Plan'), image, t('Road Plan')));
    const { body: since, linked } = linkAll(body, 'Road Plan');
    expect(linked).toBe(1);
    expect(since).toEqual(doc(p(t('Road'), { type: 'hardBreak' }, t('Plan'), image, reference())));
  });

  it('changes no block but those a mention is in', () => {
    const [before, named] = [p(t('Nothing')), p(t('Plan'))];
    const list: BodyNode = {
      type: 'bulletList',
      content: [{ type: 'listItem', content: [named] }],
    };
    const { body } = linkAll(doc(before, list));
    expect(body.content?.[0]).toEqual(before);
    expect(body.content?.[1]?.content?.[0]?.content).toEqual([p(reference())]);
  });

  it('has nothing left to link once all are, and takes no empty body or name', () => {
    const { body } = linkAll(doc(p(t('Plan, plan'))));
    expect(linkAll(body)).toEqual({ body, linked: 0 });
    expect(mentionsIn(null, 'Plan')).toEqual([]);
    expect(mentionsIn(doc(p(t('Plan'))), '  ')).toEqual([]);
  });

  it('links a bounded number at once', () => {
    const body = doc(p(t('Plan '.repeat(MENTIONS_MAX + 20))));
    expect(linkAll(body).linked).toBe(MENTIONS_MAX);
  });
});

describe('what the server links in a card', () => {
  const links = (...content: BodyNode[]) => serverLinks(doc(p(...content)), 'Plan');
  const safely = (...content: BodyNode[]) => links(...content).safe;
  const commented = (text: string) => t(text, mark('inlineComment', { threadId: 'c1' }));

  it('is asked for only where its first mention is safe', () => {
    expect(safely(t('The Plan and Plan_v2'))).toBe(true);
    expect(safely(t('Plan_v2 and the Plan'))).toBe(false);
    expect(safely(t('Nothing'))).toBe(false);
  });

  it('is each link by title, before any mention', () => {
    expect(safely(t('Plan_v2, then [[Plan]]'))).toBe(true);
    expect(safely(t('The Plan, [[Plan]] and [['), commented('Plan'), t(']]'))).toBe(false);
  });

  it('is no link by title over code or a link, but the mention the server falls back to', () => {
    const over = (held: BodyNode) => [t('Planété [[Plan|'), held, t(']]')];
    expect(safely(...over(t('x', mark('code'))))).toBe(false);
    expect(safely(...over(t('x', mark('link', { href: 'https://a.test' }))))).toBe(false);
  });

  it('is the first mention where a link by title over code is after it', () => {
    expect(safely(t('The Plan, [[Plan|'), t('x', mark('code')), t(']]'))).toBe(true);
  });

  it('is looked for in the whole body, past the mentions a list shows', () => {
    const [plain, about] = [p(t('[[Plan]]')), p(commented('[[Plan]]'))];
    expect(serverLinks(doc(plain, about), 'Plan').safe).toBe(false);
    expect(serverLinks(doc(plain, p(t('Plan_v2'))), 'Plan').safe).toBe(true);
    const many = t('Plan '.repeat(MENTIONS_MAX + 20));
    expect(safely(many)).toBe(true);
    expect(safely(many, commented('Plan'))).toBe(true);
    expect(safely(many, t('[['), commented('Plan'), t(']]'))).toBe(false);
    expect(safely(many, t('[[Plan]]'))).toBe(true);
    const links = '[[Plan]] '.repeat(MENTIONS_MAX + 20);
    expect(safely(t(links), commented('[[Plan]]'))).toBe(false);
  });

  it('tells what is in the way of it, or else what is linked', () => {
    const matched = (...content: BodyNode[]) =>
      links(...content).mentions.map(({ context }) => context.before + context.matched);
    expect(matched(t('A Plan_v2 and the Plan'))).toEqual(['A Plan']);
    expect(matched(t('A Plan, [[Plan]], '), commented('[[Plan]]'))).toEqual([
      'A Plan, [[Plan]], [[Plan]]',
    ]);
    expect(matched(t('A Plan and a [[Plan]]'))).toEqual(['A Plan and a [[Plan]]']);
    expect(matched(t('Nothing'))).toEqual([]);
  });
});

describe('the words around a mention', () => {
  it('are on one line, cut with an ellipsis', () => {
    const long = 'word '.repeat(40);
    const [mention] = mentionsIn(doc(p(t(`${long}the Plan ${long}`))), 'plan');
    expect(mention?.context.matched).toBe('Plan');
    expect(mention?.context.before).toMatch(/^….{1,60}the $/);
    expect(mention?.context.after).toMatch(/^ word.{1,60}…$/);
  });

  it('are whole where the block is short, with an ellipsis for what is no text', () => {
    const [mention] = mentionsIn(
      doc(p(reference('x'), t(' in'), { type: 'hardBreak' }, t('the Plan.'))),
      'Plan',
    );
    expect(mention?.context).toEqual({ before: '… in the ', matched: 'Plan', after: '.' });
  });

  it('end with a whole word, and in the middle of a text without spaces', () => {
    const [mention] = mentionsIn(
      doc(p(t(`${'needless '.repeat(20)}Plan${' needless'.repeat(20)}`))),
      'Plan',
    );
    expect(mention?.context.before).toMatch(/^…needless /);
    expect(mention?.context.after).toMatch(/ needless…$/);
    const [korean] = mentionsIn(doc(p(t(`계획${'가'.repeat(90)}`))), '계획');
    expect(korean?.context.after).toBe(`${'가'.repeat(60)}…`);
  });

  it('cut no letter of two units in half', () => {
    const [mention] = mentionsIn(doc(p(t(`${'😀'.repeat(80)} Plan`))), 'Plan');
    expect(mention?.context.before).toBe(`…${'😀'.repeat(59)} `);
  });
});

describe('the references to a page in a body', () => {
  it('come with the words around each, whatever it is called', () => {
    const body = doc(p(t('See '), reference(), t(' first')), p(reference('other')), p(reference()));
    expect(referencesIn(body, ID)).toEqual({
      embedded: false,
      contexts: [
        { before: 'See ', matched: '', after: ' first' },
        { before: '', matched: '', after: '' },
      ],
    });
  });

  it('tell of a body that shows the page whole', () => {
    const body = doc({ type: 'transclusion', attrs: { id: ID } });
    expect(referencesIn(body, ID)).toEqual({ embedded: true, contexts: [] });
    expect(referencesIn(null, ID)).toEqual({ embedded: false, contexts: [] });
  });
});
