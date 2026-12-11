/**
 * The dialogs of a published site and of its settings: a line break typed in the
 * site's description is kept as a space, since the server keeps no control character;
 * a title or a description the server refuses is marked at its field; a copy being
 * made can be neither closed away nor asked twice; and a search typed but not yet asked
 * finds nothing yet, rather than nothing at all. A site brought back from the trash is
 * off, and says so when another site took its address meanwhile.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import SiteCloneDialog from '$lib/features/public-site/SiteCloneDialog.svelte';
import SiteSearchDialog from '$lib/features/public-site/SiteSearchDialog.svelte';
import { SiteView } from '$lib/features/public-site/site-view.svelte.ts';
import PublicSiteSettingsSection from '$lib/features/shell/PublicSiteSettingsSection.svelte';
import { m } from '$lib/i18n/paraglide/messages.js';
import { NO_SITE } from '$lib/state/public-site.ts';
import { BackendError } from '$lib/state/problems.ts';
import type { SiteReader } from '$lib/state/site-reader.ts';
import { firstKanban } from '$lib/state/workspace-entry.ts';

import { setup } from '../state/support.ts';

afterEach(cleanup);

/** The settings section of a board of the shared workspace, published, opened. */
async function publishedSection() {
  const made = setup();
  const workspaces = await made.backend.workspaces();
  const shared = workspaces.find((one) => one.kind !== 'personal');
  if (!shared) throw new Error('no shared workspace');
  await made.workspace.load(shared.id);
  const { board } = await made.backend.createBoard(
    shared.id,
    { title: 'Handbook' },
    firstKanban([], 'Board'),
  );
  render(PublicSiteSettingsSection, {
    props: { workspace: made.workspace, container: board, openVersion: 0 },
  });
  const enabled = await screen.findByTestId('share-site-enabled');
  await waitFor(() => {
    expect(enabled.hasAttribute('disabled')).toBe(false);
  });
  await fireEvent.click(enabled);
  return { ...made, board };
}

describe('the settings of a site', () => {
  it('keeps a line break of the description as a space', async () => {
    const { backend, board } = await publishedSection();
    const about = await screen.findByTestId('share-site-description');
    await fireEvent.input(about, { target: { value: 'Our handbook.\nUpdated weekly.' } });
    await fireEvent.click(screen.getByTestId('share-site-save'));
    await waitFor(async () => {
      expect((await backend.publicSite(board.id)).siteDescription).toBe(
        'Our handbook. Updated weekly.',
      );
    });
  });

  it('marks the field of a title the server refused, and reports nothing else', async () => {
    const { backend, workspace } = await publishedSection();
    const report = vi.spyOn(workspace, 'report');
    const refusal = { pointer: '/siteTitle', detail: 'too long', reason: 'too_long' };
    vi.spyOn(backend, 'setPublicSite').mockRejectedValueOnce(
      new BackendError(400, { errors: [refusal] }),
    );
    const title = await screen.findByTestId('share-site-title');
    await fireEvent.input(title, { target: { value: 'A title' } });
    await fireEvent.click(screen.getByTestId('share-site-save'));
    await waitFor(() => {
      expect(title.getAttribute('aria-invalid')).toBe('true');
    });
    expect(screen.getByTestId('share-site-description').hasAttribute('aria-invalid')).toBe(false);
    expect(report).not.toHaveBeenCalled();
  });
});

describe('a site brought back from the trash', () => {
  /** A board of the shared workspace published at `handbook`, then put in the trash. */
  async function trashedSite() {
    const made = setup();
    const workspaces = await made.backend.workspaces();
    const shared = workspaces.find((one) => one.kind !== 'personal');
    if (!shared) throw new Error('no shared workspace');
    await made.workspace.load(shared.id);
    const views = firstKanban([], 'Board');
    const { board } = await made.backend.createBoard(shared.id, { title: 'Handbook' }, views);
    const site = { ...NO_SITE, slug: 'handbook', enabled: true, siteTitle: 'Our handbook' };
    await made.backend.setPublicSite(board.id, site);
    await made.backend.setPublicLink(board.id, { enabled: true });
    await made.backend.deleteContainer(board.id);
    return { ...made, shared, board };
  }

  async function section(made: Awaited<ReturnType<typeof trashedSite>>) {
    render(PublicSiteSettingsSection, {
      props: { workspace: made.workspace, container: made.board, openVersion: 0 },
    });
    const enabled = await screen.findByTestId('share-site-enabled');
    await waitFor(() => {
      expect(enabled.hasAttribute('disabled')).toBe(false);
    });
    return enabled;
  }

  it('is off, with its address and its words, and its link off without its token', async () => {
    const made = await trashedSite();
    await made.backend.restoreContainer(made.board.id);
    const enabled = await section(made);
    expect(enabled.getAttribute('aria-checked')).toBe('false');
    expect(screen.queryByTestId('share-site-slug-lost')).toBeNull();
    const kept = await made.backend.publicSite(made.board.id);
    expect([kept.slug, kept.siteTitle, kept.enabled]).toEqual(['handbook', 'Our handbook', false]);
    expect(await made.backend.publicLink(made.board.id)).toEqual({ enabled: false, token: '' });
  });

  it('says so when another site took its address meanwhile', async () => {
    const made = await trashedSite();
    const views = firstKanban([], 'Board');
    const other = await made.backend.createBoard(made.shared.id, { title: 'Other' }, views);
    await made.backend.setPublicSite(other.board.id, { ...NO_SITE, slug: 'handbook' });
    await made.backend.restoreContainer(made.board.id);
    const enabled = await section(made);
    expect(enabled.getAttribute('aria-checked')).toBe('false');
    expect(screen.getByTestId('share-site-slug-lost').textContent).toContain(
      m.share_site_slug_lost(),
    );
    // Its title's address is the one taken: turned on, the field is left for a new one.
    await fireEvent.click(enabled);
    expect((await screen.findByTestId<HTMLInputElement>('share-site-slug')).value).toBe('');
    expect((await made.backend.publicSite(made.board.id)).slug).toBe('');
  });
});

describe('the copy of a site', () => {
  it('cannot be closed away while it is made, nor asked twice by opening the dialog again', async () => {
    let finish: (id: string) => void = () => undefined;
    const clone = vi.fn<SiteReader['clone']>(
      () => new Promise<string>((resolve) => (finish = resolve)),
    );
    const reader: SiteReader = {
      shell: () => Promise.reject(new Error('not read here')),
      page: () => Promise.reject(new Error('not read here')),
      search: () => Promise.resolve([]),
      fileUrl: () => '',
      targets: () => Promise.resolve([{ id: 'w1', name: 'Acme', kind: 'shared' }]),
      clone,
    };
    const props = {
      open: true,
      view: new SiteView(() => Promise.resolve(reader)),
      slug: 'handbook',
      siteTitle: 'Handbook',
      copyHref: (workspaceId: string, containerId: string) => `/w/${workspaceId}/${containerId}`,
      onsignin: () => undefined,
    };
    const { rerender } = render(SiteCloneDialog, { props });
    const closer = () => document.querySelector('[data-slot="dialog-close"]');
    const confirm = await screen.findByTestId('site-clone-confirm');
    await waitFor(() => {
      expect(confirm.hasAttribute('disabled')).toBe(false);
    });
    expect(closer()).not.toBeNull();
    await fireEvent.click(confirm);
    await waitFor(() => {
      expect(closer()).toBeNull();
    });
    await rerender({ ...props, open: false });
    await rerender({ ...props, open: true });
    const again = await screen.findByTestId('site-clone-confirm');
    expect(again.hasAttribute('disabled')).toBe(true);
    await fireEvent.click(again);
    expect(clone).toHaveBeenCalledTimes(1);
    finish('copy');
    expect((await screen.findByTestId('site-clone-open')).getAttribute('href')).toBe('/w/w1/copy');
  });
});

describe('the search of a site', () => {
  it('says nothing is found only once the words typed were asked', async () => {
    let answer: (hits: []) => void = () => undefined;
    const search = vi.fn<SiteReader['search']>(() => new Promise((resolve) => (answer = resolve)));
    const reader: SiteReader = {
      shell: () => Promise.reject(new Error('not read here')),
      page: () => Promise.reject(new Error('not read here')),
      search,
      fileUrl: () => '',
      targets: () => Promise.resolve([]),
      clone: () => Promise.resolve(''),
    };
    const view = new SiteView(() => Promise.resolve(reader));
    render(SiteSearchDialog, {
      props: {
        open: true,
        view,
        slug: 'handbook',
        hrefOf: (id: string) => id,
        onpick: () => undefined,
      },
    });
    const input = await screen.findByTestId('site-search-input');
    await fireEvent.input(input, { target: { value: 'guide' } });
    expect(screen.queryByText(m.site_search_empty())).toBeNull();
    expect(screen.getByText(m.site_loading())).toBeTruthy();
    await waitFor(() => {
      expect(search).toHaveBeenCalledTimes(1);
    });
    answer([]);
    expect(await screen.findByText(m.site_search_empty())).toBeTruthy();
  });
});
