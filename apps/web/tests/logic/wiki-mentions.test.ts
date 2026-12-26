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
  serverLinksSafely,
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
    expect(linkMentions(body, 'Plan', ID, 'first')).toEqual({
      linked: 1,
      body: doc(p(t('The '), reference(), t(' is a Plan.')), p(t('No plan yet'))),
    });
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
  const safely = (...content: BodyNode[]) =>
    serverLinksSafely(mentionsIn(doc(p(...content)), 'Plan'));

  it('is asked for only where its first mention is safe', () => {
    expect(safely(t('The Plan and Plan_v2'))).toBe(true);
    expect(safely(t('Plan_v2 and the Plan'))).toBe(false);
    expect(safely(t('Nothing'))).toBe(false);
  });

  it('is each link by title, before any mention', () => {
    expect(safely(t('Plan_v2, then [[Plan]]'))).toBe(true);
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
