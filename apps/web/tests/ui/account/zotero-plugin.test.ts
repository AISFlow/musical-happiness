/**
 * Lazy Zotero plugin download and setup section in Account Settings:
 * verifies root and basePath download/server/update URLs, download status
 * feedback, copy controls, and localized copy in English and Korean.
 */
import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import { afterEach, describe, expect, it } from 'vitest';

import ZoteroPluginSection from '$lib/features/zotero-plugin/ZoteroPluginSection.svelte';
import { setLocale } from '$lib/i18n/paraglide/runtime.js';

afterEach(() => {
  void setLocale('en', { reload: false });
  cleanup();
});

describe('ZoteroPluginSection', () => {
  it('renders download link, server URL, setup steps, and update manifest URL', async () => {
    render(ZoteroPluginSection, {
      props: {
        origin: 'https://fvoci.example/',
      },
    });

    const download = screen.getByTestId<HTMLAnchorElement>('zotero-plugin-download');
    expect(download.getAttribute('href')).toBe('https://fvoci.example/downloads/zotero/fvoci.xpi');
    expect(download.getAttribute('download')).toBe('fvoci.xpi');
    expect(screen.getByTestId('zotero-plugin-server-url').textContent.trim()).toBe(
      'https://fvoci.example',
    );
    expect(screen.getByTestId('zotero-plugin-updates-url').textContent.trim()).toBe(
      'https://fvoci.example/downloads/zotero/updates.json',
    );
    expect(screen.getByTestId('zotero-plugin-meta').textContent).toContain('10.0–11.*');
    expect(screen.getByTestId('zotero-plugin').textContent).toContain('Connect & Configure WebDAV');
    expect(screen.getByTestId('zotero-plugin').textContent).toContain('Sync Now');
    const summary = screen.getByTestId('zotero-plugin').querySelector('details summary');
    expect(summary?.className).toContain('select-none');

    download.addEventListener('click', (event) => {
      event.preventDefault();
    });
    await fireEvent.click(download);
    expect(screen.getByTestId('zotero-plugin-status').textContent).toContain('fvoci.xpi');
  });

  it('prefixes download and server URLs with a configured basePath and renders Korean copy', async () => {
    await setLocale('ko', { reload: false });
    render(ZoteroPluginSection, {
      props: {
        origin: 'https://campus.example',
        basePath: '/fvoci/',
      },
    });

    expect(screen.getByTestId('zotero-plugin-download').getAttribute('href')).toBe(
      'https://campus.example/fvoci/downloads/zotero/fvoci.xpi',
    );
    expect(screen.getByTestId('zotero-plugin-server-url').textContent.trim()).toBe(
      'https://campus.example/fvoci',
    );
    expect(screen.getByTestId('zotero-plugin-updates-url').textContent.trim()).toBe(
      'https://campus.example/fvoci/downloads/zotero/updates.json',
    );
    expect(screen.getByRole('heading', { name: 'Zotero 플러그인' })).toBeTruthy();
    expect(screen.getByTestId('zotero-plugin').textContent).toContain('연결 및 WebDAV 설정');
    expect(screen.getByTestId('zotero-plugin').textContent).toContain('지금 동기화');
  });
});
