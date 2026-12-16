import { describe, expect, it, vi } from 'vitest';

import {
  buildAttachmentLookup,
  collectAttachmentFileIds,
  formatAttachmentTarget,
  resolveAttachmentsForBlocks,
  resolveAttachmentTarget,
} from '$lib/editor/attachments-markdown.ts';
import type { DocNode } from '$lib/editor/schema.ts';

describe('buildAttachmentLookup', () => {
  it('disambiguates duplicate filenames deterministically, reserving existing taken names', () => {
    const lookup = buildAttachmentLookup([
      { id: 'f1', name: 'photo.jpg' },
      { id: 'f2', name: 'photo.jpg' },
      { id: 'f3', name: 'photo.jpg' },
      { id: 'f4', name: 'report.pdf' },
    ]);

    expect(lookup.byId.get('f1')).toEqual({
      id: 'f1',
      originalName: 'photo.jpg',
      displayName: 'photo.jpg',
    });
    expect(lookup.byId.get('f2')).toEqual({
      id: 'f2',
      originalName: 'photo.jpg',
      displayName: 'photo (2).jpg',
    });
    expect(lookup.byId.get('f3')).toEqual({
      id: 'f3',
      originalName: 'photo.jpg',
      displayName: 'photo (3).jpg',
    });
    expect(lookup.byDisplayName.get('photo.jpg')).toBe('f1');
    expect(lookup.byDisplayName.get('photo (2).jpg')).toBe('f2');
    expect(lookup.byDisplayName.get('photo (3).jpg')).toBe('f3');
    // Canonical originalName points to the oldest file.
    expect(lookup.byOriginalName.get('photo.jpg')).toBe('f1');
    expect(lookup.byOriginalName.get('report.pdf')).toBe('f4');
  });

  it('skips an already-taken suffixed name so real files never collide', () => {
    const lookup = buildAttachmentLookup([
      { id: 'existing-two', name: 'photo (2).jpg' },
      { id: 'first', name: 'photo.jpg' },
      { id: 'second', name: 'photo.jpg' },
    ]);

    expect(lookup.byId.get('existing-two')?.displayName).toBe('photo (2).jpg');
    expect(lookup.byId.get('first')?.displayName).toBe('photo.jpg');
    expect(lookup.byId.get('second')?.displayName).toBe('photo (3).jpg');
    expect(lookup.byDisplayName.get('photo (2).jpg')).toBe('existing-two');
    expect(lookup.byDisplayName.get('photo (3).jpg')).toBe('second');
  });

  it('handles case-insensitive duplicates, extensionless files, dotfiles, duplicate IDs, and NFD names', () => {
    const nfd = '오사카 첫날.jpg'.normalize('NFD');
    const lookup = buildAttachmentLookup([
      { id: 'a', name: 'Photo.JPG' },
      { id: 'a', name: 'Photo.JPG' }, // duplicate id ignored
      { id: 'b', name: 'photo.jpg' },
      { id: 'c', name: 'README' },
      { id: 'd', name: 'README' },
      { id: 'e', name: '.gitignore' },
      { id: 'f', name: '.gitignore' },
      { id: 'k', name: nfd },
    ]);

    expect(lookup.byId.get('a')?.displayName).toBe('Photo.JPG');
    expect(lookup.byId.get('b')?.displayName).toBe('photo (2).jpg');
    expect(lookup.byId.get('c')?.displayName).toBe('README');
    expect(lookup.byId.get('d')?.displayName).toBe('README (2)');
    expect(lookup.byId.get('e')?.displayName).toBe('.gitignore');
    expect(lookup.byId.get('f')?.displayName).toBe('.gitignore (2)');
    expect(lookup.byId.get('k')?.displayName).toBe('오사카 첫날.jpg');
  });
});

describe('formatAttachmentTarget', () => {
  it('leaves plain filenames unbracketed and wraps whitespace, parens, angle brackets, or control chars', () => {
    expect(formatAttachmentTarget('photo.jpg')).toBe('attachments/photo.jpg');
    expect(formatAttachmentTarget('오사카.jpg')).toBe('attachments/오사카.jpg');
    expect(formatAttachmentTarget('오사카 첫날.jpg')).toBe('<attachments/오사카 첫날.jpg>');
    expect(formatAttachmentTarget('photo (2).jpg')).toBe('<attachments/photo (2).jpg>');
    expect(formatAttachmentTarget('a(1).png')).toBe('<attachments/a(1).png>');
    expect(formatAttachmentTarget('tab\tname.png')).toBe('<attachments/tab\tname.png>');
    expect(formatAttachmentTarget('a<b>.png')).toBe('<attachments/a%3Cb%3E.png>');
    expect(formatAttachmentTarget('100% done.pdf')).toBe('<attachments/100% done.pdf>');
    expect(formatAttachmentTarget('a%2Fb.png')).toBe('attachments/a%252Fb.png');
    expect(formatAttachmentTarget('a%20b.png')).toBe('attachments/a%2520b.png');
    expect(formatAttachmentTarget('a&b.pdf')).toBe('attachments/a%26b.pdf');
    expect(formatAttachmentTarget('a&amp;b.pdf')).toBe('attachments/a%26amp;b.pdf');
    expect(formatAttachmentTarget('foo\\bar.png')).toBe('attachments/foo%5Cbar.png');
    expect(formatAttachmentTarget('foo bar\\')).toBe('<attachments/foo bar%5C>');
    expect(formatAttachmentTarget('photo.jpg ')).toBe('<attachments/photo.jpg%20>');
    expect(formatAttachmentTarget(' photo.jpg')).toBe('<attachments/%20photo.jpg>');
  });
});

describe('resolveAttachmentTarget', () => {
  const lookup = buildAttachmentLookup([
    { id: 'p1', name: 'photo.jpg' },
    { id: 'p2', name: 'photo.jpg' },
    { id: 'p-trail', name: 'photo.jpg ' },
    { id: 'p-lead', name: ' photo.jpg' },
    { id: 'ko', name: '오사카 첫날.jpg' },
    { id: 'pct', name: '100% done.pdf' },
    { id: 'ang', name: 'a<b>.png' },
    { id: 'sp', name: 'a b.png' },
    { id: 'lit20', name: 'a%20b.png' },
    { id: 'lit2f', name: 'a%2Fb.png' },
    { id: 'amp', name: 'a&b.pdf' },
    { id: 'amp-ent', name: 'a&amp;b.pdf' },
    { id: 'bs1', name: 'foo\\bar.png' },
    { id: 'bs2', name: 'foo bar\\' },
  ]);

  it('resolves relative attachments/ paths, bare filenames, angle brackets, percent encoding, and Korean NFC/NFD', () => {
    expect(resolveAttachmentTarget('attachments/photo.jpg', lookup)).toBe('p1');
    expect(resolveAttachmentTarget('./attachments/photo.jpg', lookup)).toBe('p1');
    expect(resolveAttachmentTarget('../attachments/photo.jpg', lookup)).toBe('p1');
    expect(resolveAttachmentTarget('../../attachments/photo.jpg', lookup)).toBe('p1');
    expect(resolveAttachmentTarget('photo.jpg', lookup)).toBe('p1');
    expect(resolveAttachmentTarget('./photo.jpg', lookup)).toBe('p1');
    expect(resolveAttachmentTarget('<attachments/photo (2).jpg>', lookup)).toBe('p2');
    expect(resolveAttachmentTarget('attachments/photo%20(2).jpg', lookup)).toBe('p2');
    expect(resolveAttachmentTarget('  <attachments/오사카 첫날.jpg>  ', lookup)).toBe('ko');
    expect(
      resolveAttachmentTarget(`attachments/${'오사카 첫날.jpg'.normalize('NFD')}`, lookup),
    ).toBe('ko');
    expect(
      resolveAttachmentTarget(`attachments/${encodeURIComponent('오사카 첫날.jpg')}`, lookup),
    ).toBe('ko');
    expect(resolveAttachmentTarget('<attachments/100% done.pdf>', lookup)).toBe('pct');
    expect(resolveAttachmentTarget('attachments/100%%20done.pdf', lookup)).toBe('pct');
    expect(resolveAttachmentTarget('<attachments/a%3Cb%3E.png>', lookup)).toBe('ang');
  });

  it('disambiguates trailing/leading spaces, literal %20/%2F, HTML entities, and backslashes', () => {
    expect(resolveAttachmentTarget(formatAttachmentTarget('photo.jpg'), lookup)).toBe('p1');
    expect(resolveAttachmentTarget(formatAttachmentTarget('photo.jpg '), lookup)).toBe('p-trail');
    expect(resolveAttachmentTarget('attachments/photo.jpg ', lookup)).toBe('p-trail');
    expect(resolveAttachmentTarget('<attachments/photo.jpg >', lookup)).toBe('p-trail');
    expect(resolveAttachmentTarget(formatAttachmentTarget(' photo.jpg'), lookup)).toBe('p-lead');

    expect(resolveAttachmentTarget(formatAttachmentTarget('a b.png'), lookup)).toBe('sp');
    expect(resolveAttachmentTarget(formatAttachmentTarget('a%20b.png'), lookup)).toBe('lit20');
    expect(resolveAttachmentTarget(formatAttachmentTarget('a%2Fb.png'), lookup)).toBe('lit2f');

    expect(resolveAttachmentTarget(formatAttachmentTarget('a&b.pdf'), lookup)).toBe('amp');
    expect(resolveAttachmentTarget(formatAttachmentTarget('a&amp;b.pdf'), lookup)).toBe('amp-ent');

    expect(resolveAttachmentTarget(formatAttachmentTarget('foo\\bar.png'), lookup)).toBe('bs1');
    expect(resolveAttachmentTarget(formatAttachmentTarget('foo bar\\'), lookup)).toBe('bs2');
  });

  it('rejects URI schemes, absolute paths, fragments, and nested non-attachment paths', () => {
    for (const bad of [
      '',
      '   ',
      'https://example.com/attachments/photo.jpg',
      'http://example.com/photo.jpg',
      'mailto:user@example.com',
      'javascript:alert(1)',
      'fvoci-file://p1',
      '/attachments/photo.jpg',
      '/photo.jpg',
      '#photo.jpg',
      'attachments/sub/photo.jpg',
      'other/photo.jpg',
      '../photo.jpg',
      'attachments/sub%2Fphoto.jpg',
      'attachments/unknown.jpg',
    ]) {
      expect(resolveAttachmentTarget(bad, lookup), bad).toBeUndefined();
    }
  });
});

describe('collectAttachmentFileIds & resolveAttachmentsForBlocks', () => {
  it('merges container file list with fileDetails fallback and recovers when list loading fails', async () => {
    const blocks: DocNode[] = [
      { type: 'image', attrs: { fileId: 'from-list' } },
      {
        type: 'callout',
        attrs: { tone: 'info' },
        content: [{ type: 'file', attrs: { fileId: 'from-details' } }],
      },
    ];
    expect(collectAttachmentFileIds(blocks)).toEqual(['from-list', 'from-details']);

    const readDetails = vi.fn((id: string) =>
      Promise.resolve(id === 'from-details' ? { name: 'spec.pdf', size: 12 } : null),
    );
    const lookup = await resolveAttachmentsForBlocks(
      () => Promise.resolve([{ id: 'from-list', name: 'hero.png' }]),
      blocks,
      readDetails,
    );
    expect(lookup.byId.get('from-list')?.displayName).toBe('hero.png');
    expect(lookup.byId.get('from-details')?.displayName).toBe('spec.pdf');
    expect(readDetails).toHaveBeenCalledTimes(1);
    expect(readDetails).toHaveBeenCalledWith('from-details');

    const fallbackOnly = await resolveAttachmentsForBlocks(
      () => Promise.reject(new Error('offline')),
      blocks,
      (id) => Promise.resolve(id === 'from-list' ? { name: 'hero.png' } : { name: 'spec.pdf' }),
    );
    expect(fallbackOnly.byId.get('from-list')?.displayName).toBe('hero.png');
    expect(fallbackOnly.byId.get('from-details')?.displayName).toBe('spec.pdf');
  });
});
