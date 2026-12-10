/**
 * Unit tests for safe citation Markdown parsing (`citation-markdown.ts`) and
 * ⌘J / Ctrl+J workspace AI shortcut matching (`keys.ts`).
 */
import { describe, expect, it } from 'vitest';

import { opensWorkspaceAi, workspaceAiKeysLabel, workspaceAiKeysNames } from '$lib/keys.ts';
import { parseCitedMarkdown } from '$lib/features/ai/citation-markdown.ts';

describe('parseCitedMarkdown', () => {
  it('parses headings, lists, emphasis, safe links, and valid inline citations', () => {
    const blocks = parseCitedMarkdown(
      '# 배포 요약\n\n스테이징은 **5월 14일**입니다 [1]. 없는 인용은 [9] 그대로 둡니다.\n\n- 체크리스트 확인 [2]\n- [문서](/w/ws-1/wiki/w-1?page=p-1#top)',
      new Set([1, 2]),
    );
    expect(blocks).toHaveLength(3);
    expect(blocks[0]).toMatchObject({ kind: 'heading', depth: 1 });
    expect(blocks[1]).toEqual({
      kind: 'paragraph',
      children: [
        { kind: 'text', text: '스테이징은 ' },
        { kind: 'strong', children: [{ kind: 'text', text: '5월 14일' }] },
        { kind: 'text', text: '입니다 ' },
        { kind: 'citation', index: 1 },
        { kind: 'text', text: '. 없는 인용은 [9] 그대로 둡니다.' },
      ],
    });
    expect(blocks[2]).toMatchObject({ kind: 'list', ordered: false });
    if (blocks[2]?.kind === 'list') {
      expect(blocks[2].items[0]).toEqual([
        { kind: 'text', text: '체크리스트 확인 ' },
        { kind: 'citation', index: 2 },
      ]);
      expect(blocks[2].items[1]).toEqual([
        {
          kind: 'link',
          href: '/w/ws-1/wiki/w-1?page=p-1#top',
          children: [{ kind: 'text', text: '문서' }],
        },
      ]);
    }
  });

  it('strips unsafe javascript: links into plain text without dropping children', () => {
    const blocks = parseCitedMarkdown('[클릭](javascript:alert(1)) [1]', new Set([1]));
    expect(blocks).toEqual([
      {
        kind: 'paragraph',
        children: [
          { kind: 'text', text: '클릭' },
          { kind: 'text', text: ' ' },
          { kind: 'citation', index: 1 },
        ],
      },
    ]);
  });
});

describe('links of an answer', () => {
  // A source the asker reads can tell the model to link out with what other sources say:
  // only a path of this app is a link, anything else is shown as its text.
  it.each([
    'https://attacker.example/?q=secret',
    'http://attacker.example/',
    '//attacker.example/?q=secret',
    '/\\attacker.example/?q=secret',
    'mailto:attacker@example.com?body=secret',
  ])('shows %s as text', (href) => {
    const blocks = parseCitedMarkdown(`[출처](${href}) [1]`, new Set([1]));
    expect(blocks).toEqual([
      {
        kind: 'paragraph',
        children: [
          { kind: 'text', text: '출처' },
          { kind: 'text', text: ' ' },
          { kind: 'citation', index: 1 },
        ],
      },
    ]);
  });
});

describe('opensWorkspaceAi', () => {
  const keyEvent = (overrides: Partial<KeyboardEvent>): KeyboardEvent =>
    ({
      key: 'j',
      code: 'KeyJ',
      metaKey: false,
      ctrlKey: false,
      altKey: false,
      shiftKey: false,
      defaultPrevented: false,
      isComposing: false,
      ...overrides,
    }) as KeyboardEvent;

  it('matches Cmd+J on macOS and Ctrl+J elsewhere, including Korean KeyJ fallback', () => {
    expect(opensWorkspaceAi(keyEvent({ metaKey: true }), 'MacIntel')).toBe(true);
    expect(opensWorkspaceAi(keyEvent({ ctrlKey: true }), 'MacIntel')).toBe(false);
    expect(opensWorkspaceAi(keyEvent({ ctrlKey: true }), 'Linux x86_64')).toBe(true);
    expect(opensWorkspaceAi(keyEvent({ key: 'ㅓ', code: 'KeyJ', ctrlKey: true }), 'Linux')).toBe(
      true,
    );
    expect(opensWorkspaceAi(keyEvent({ ctrlKey: true, shiftKey: true }), 'Linux')).toBe(false);
    expect(opensWorkspaceAi(keyEvent({ ctrlKey: true, isComposing: true }), 'Linux')).toBe(false);
    expect(workspaceAiKeysLabel('MacIntel')).toBe('⌘J');
    expect(workspaceAiKeysLabel('Linux')).toBe('Ctrl+J');
    expect(workspaceAiKeysNames('MacIntel')).toBe('Meta+J');
    expect(workspaceAiKeysNames('Linux')).toBe('Control+J');
  });
});
