import { Editor } from '@tiptap/core';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it } from 'vitest';

import PageBannerHeader from '$lib/components/page-banner/PageBannerHeader.svelte';
import { fallbackBookmarkOf, resolveBookmark } from '$lib/editor/bookmark-card.ts';
import { columnEntries } from '$lib/editor/columns.ts';
import { bodyExtensions } from '$lib/editor/extensions.ts';
import { markdownToBlocks } from '$lib/editor/markdown.ts';
import { toStoredDoc, validateDoc, type DocNode } from '$lib/editor/schema.ts';
import { markdownOf } from '$lib/state/memory/markdown-writer.ts';
import { bookmarkUnfurlerOf, pageAppearanceHost } from '$lib/state/page-appearance-host.ts';

import { setup } from '../state/support.ts';

const PNG_1X1 = new Uint8Array([
  0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
  0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
  0x89, 0x00, 0x00, 0x00, 0x0a, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x00, 0x01, 0x00, 0x00,
  0x05, 0x00, 0x01, 0x0d, 0x0a, 0x2d, 0xb4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae,
  0x42, 0x60, 0x82,
]);

let activeEditor: Editor | undefined;

afterEach(() => {
  activeEditor?.destroy();
  activeEditor = undefined;
  cleanup();
});

function makeEditor(content?: DocNode): Editor {
  activeEditor = new Editor({
    element: document.createElement('div'),
    extensions: bodyExtensions({ history: true }),
    content: content ?? { type: 'doc', content: [{ type: 'paragraph' }] },
  });
  return activeEditor;
}

describe('/2단 & /3단 multi-column layout blocks', () => {
  it('inserts 2 or 3 columns, adds/removes columns preserving content, blocks nesting, and unwraps', () => {
    const editor = makeEditor({
      type: 'doc',
      content: [{ type: 'paragraph', content: [{ type: 'text', text: 'First column seed' }] }],
    });

    expect(columnEntries(editor).map((e) => e.value)).toEqual(['2-columns', '3-columns']);
    expect(editor.commands.setColumns(2)).toBe(true);

    let stored = toStoredDoc(editor.getJSON() as DocNode);
    expect(validateDoc(stored)).toEqual([]);
    expect(stored.content?.[0]?.type).toBe('columnList');
    expect(stored.content?.[0]?.content).toHaveLength(2);

    // Nested columns inside a columnItem are structurally disallowed.
    expect(editor.can().setColumns(2)).toBe(false);
    expect(editor.can().setColumns(3)).toBe(false);

    // Upgrade 2 columns -> 3 columns and type into the 3rd column.
    expect(editor.commands.addColumn()).toBe(true);
    editor.commands.insertContent('Third column note');
    stored = toStoredDoc(editor.getJSON() as DocNode);
    expect(stored.content?.[0]?.content).toHaveLength(3);

    // Removing the 3rd column preserves its non-empty block by merging into column 2.
    expect(editor.commands.removeColumn()).toBe(true);
    stored = toStoredDoc(editor.getJSON() as DocNode);
    expect(stored.content?.[0]?.content).toHaveLength(2);
    expect(JSON.stringify(stored.content?.[0]?.content?.[1])).toContain('Third column note');

    // Unwrapping flattens columns back into sequential top-level blocks.
    expect(editor.commands.unwrapColumns()).toBe(true);
    stored = toStoredDoc(editor.getJSON() as DocNode);
    expect(stored.content?.map((n) => n.type)).toEqual(['paragraph', 'paragraph']);
  });

  it('round-trips :::columns / :::column / ::: cleanly through Markdown', () => {
    const doc: DocNode = {
      type: 'doc',
      content: [
        {
          type: 'columnList',
          content: [
            {
              type: 'columnItem',
              content: [{ type: 'paragraph', content: [{ type: 'text', text: '왼쪽 단' }] }],
            },
            {
              type: 'columnItem',
              content: [{ type: 'paragraph', content: [{ type: 'text', text: '가운데 단' }] }],
            },
            {
              type: 'columnItem',
              content: [{ type: 'paragraph', content: [{ type: 'text', text: '오른쪽 단' }] }],
            },
          ],
        },
      ],
    };
    const md = markdownOf(doc);
    expect(md).toContain(':::columns');
    expect(md).toContain(':::column');
    const parsed = toStoredDoc({ type: 'doc', content: markdownToBlocks(md).content });
    expect(validateDoc(parsed)).toEqual([]);
    expect(parsed).toEqual(doc);
  });
});

describe('/북마크 SSRF-safe preview cards & 0% Diary/Personal egress', () => {
  it('renders sanitized bookmark cards without external images and falls back cleanly on unfurl errors', async () => {
    const ok = await resolveBookmark('https://fvoci.dev/handbook', async (url) => ({
      url,
      domain: 'fvoci.dev',
      title: '  팀 핸드북  ',
      description: '외부 이미지 핫링크 없는 안전한 미리 보기',
      siteName: 'fvoci',
    }));
    expect(ok).toBeDefined();
    expect(ok).toEqual({
      url: 'https://fvoci.dev/handbook',
      domain: 'fvoci.dev',
      title: '팀 핸드북',
      description: '외부 이미지 핫링크 없는 안전한 미리 보기',
      siteName: 'fvoci',
    });

    const fallback = await resolveBookmark('https://offline.example.org/path', async () => {
      throw new Error('422 refused');
    });
    expect(fallback).toEqual({
      url: 'https://offline.example.org/path',
      domain: 'offline.example.org',
      title: 'offline.example.org',
      description: null,
      siteName: null,
    });
    expect(fallbackBookmarkOf('javascript:alert(1)')).toBeUndefined();

    const editor = makeEditor();
    if (!ok) throw new Error('expected resolved bookmark');
    expect(editor.commands.setBookmarkCard(ok)).toBe(true);
    expect(editor.view.dom.querySelectorAll('img')).toHaveLength(0);
    const link = editor.view.dom.querySelector('a.doc-bookmark-card-link');
    expect(link?.getAttribute('href')).toBe('https://fvoci.dev/handbook');
    expect(link?.getAttribute('rel')).toBe('noopener noreferrer nofollow');
  });

  it('disables bookmark unfurl egress in personal spaces and diary entries', async () => {
    const { backend } = setup();
    const workspaces = await backend.workspaces();
    const shared = workspaces.find((w) => w.kind !== 'personal');
    const personal = workspaces.find((w) => w.kind === 'personal');
    if (!shared || !personal) throw new Error('missing workspaces');

    expect(bookmarkUnfurlerOf({ backend, info: personal }, 'page')).toBeUndefined();
    expect(bookmarkUnfurlerOf({ backend, info: shared }, 'entry')).toBeUndefined();
    expect(bookmarkUnfurlerOf({ backend, info: shared }, 'page')).toBeTypeOf('function');

    const api = await backend.pageAppearances();
    await expect(api.unfurlBookmark(personal.id, 'https://example.com')).rejects.toMatchObject({
      status: 403,
    });
    await expect(api.unfurlBookmark(shared.id, 'http://127.0.0.1/admin')).rejects.toMatchObject({
      status: 400,
    });
  });
});

describe('PageBannerHeader icon, gradient presets & uploaded cover reposition', () => {
  it('applies gradient presets, uploads raster covers, repositions vertical focal point, and removes cleanly', async () => {
    const { backend } = setup();
    const [shared] = await backend.workspaces();
    if (!shared) throw new Error('missing workspace');
    const [board] = await backend.boards(shared.id);
    if (!board) throw new Error('missing board');
    const host = pageAppearanceHost({ backend }, shared.id, 'container', board.id);
    if (!host) throw new Error('missing host');

    let syncedIcon = '';
    render(PageBannerHeader, {
      host,
      workspaceId: shared.id,
      targetKind: 'container',
      targetId: board.id,
      editable: true,
      icon: syncedIcon,
      onIconChange: (next: string) => {
        syncedIcon = next;
      },
    });

    const addCover = await screen.findByTestId('banner-add-cover');
    await fireEvent.click(addCover);

    const banner = await screen.findByTestId('page-cover-banner');
    expect(banner.getAttribute('data-cover-kind')).toBe('gradient');
    expect(banner.getAttribute('data-cover-preset')).toBe('ocean');

    await fireEvent.click(screen.getByTestId('banner-preset-sunset'));
    await waitFor(() => {
      expect(screen.getByTestId('page-cover-banner').getAttribute('data-cover-preset')).toBe(
        'sunset',
      );
    });

    const fileInput = screen.getByTestId<HTMLInputElement>('banner-file-input');
    const pngFile = new File([PNG_1X1], 'cover.png', { type: 'image/png' });
    Object.defineProperty(fileInput, 'files', { value: [pngFile], configurable: true });
    await fireEvent.change(fileInput);

    const img = await screen.findByTestId('page-cover-image');
    expect(img.style.objectPosition).toBe('50% 50%');

    await fireEvent.click(screen.getByTestId('banner-reposition'));
    const slider = screen.getByTestId<HTMLInputElement>('banner-position-slider');
    slider.value = '25';
    await fireEvent.input(slider);
    expect(screen.getByTestId('page-cover-image').style.objectPosition).toBe('50% 25%');

    await fireEvent.click(screen.getByTestId('banner-reposition-save'));
    const api = await backend.pageAppearances();
    const saved = await api.get(shared.id, 'container', board.id);
    expect(saved.coverPosition).toBe(25);

    await fireEvent.click(screen.getByTestId('banner-remove-cover'));
    await waitFor(() => {
      expect(screen.queryByTestId('page-cover-banner')).toBeNull();
    });
  });
});
