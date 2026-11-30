/**
 * The time zone of who leaves it to follow the device (`state/time-zone-sync.svelte.ts`):
 * the server is told the device's zone, the choice is kept apart, and a zone picked by
 * hand is not written over.
 */
import { flushSync } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { browserTimeZone } from '$lib/regional.ts';
import {
  BackendError,
  chooseTimeZone,
  followsDeviceTimeZone,
  syncDeviceTimeZone,
} from '$lib/state/index.ts';
import { FOLLOWS_DEVICE } from '$lib/state/time-zone-sync.svelte.ts';

import { shownFollowingDeviceTimeZone } from './shown-with.svelte.ts';
import { browserTravelsTo, setup } from './support.ts';

/** A zone the device is not in (the tests run in several: `tools/test-zones.ts`). */
const ELSEWHERE = browserTimeZone() === 'America/Lima' ? 'Europe/Oslo' : 'America/Lima';

async function entered(timeZone: string, follows?: boolean) {
  const made = setup();
  await made.backend.patchSettings({ timeZone });
  if (follows) await made.backend.patchScreenState({ [FOLLOWS_DEVICE]: '1' });
  await made.workspace.load();
  return made;
}

describe("the device's time zone", () => {
  it('is told to the server for who never set one, and "Automatic" is kept as chosen', async () => {
    const { workspace, backend } = await entered('auto');
    expect(await syncDeviceTimeZone(workspace)).toBe(true);
    expect((await backend.settings()).timeZone).toBe(browserTimeZone());
    expect((await backend.screenState())[FOLLOWS_DEVICE]).toBe('1');
    expect(followsDeviceTimeZone(workspace)).toBe(true);
    // Once for the workspace: a second time tells nothing.
    expect(await syncDeviceTimeZone(workspace)).toBe(false);
  });

  it('is told again where the reader follows the device and the zone kept is another', async () => {
    const { workspace, backend } = await entered(ELSEWHERE, true);
    expect(await syncDeviceTimeZone(workspace)).toBe(true);
    expect((await backend.settings()).timeZone).toBe(browserTimeZone());
    expect(followsDeviceTimeZone(workspace)).toBe(true);
  });

  it('is not told over a zone picked by hand', async () => {
    const { workspace, backend } = await entered(ELSEWHERE);
    expect(await syncDeviceTimeZone(workspace)).toBe(false);
    expect((await backend.settings()).timeZone).toBe(ELSEWHERE);
    expect(followsDeviceTimeZone(workspace)).toBe(false);
  });

  it('is what "Automatic" picks, and a zone picked by hand ends following it', async () => {
    const { workspace, backend } = await entered(ELSEWHERE);
    await syncDeviceTimeZone(workspace);

    await chooseTimeZone(workspace, 'auto');
    expect(followsDeviceTimeZone(workspace)).toBe(true);
    expect((await backend.settings()).timeZone).toBe(browserTimeZone());
    expect((await backend.screenState())[FOLLOWS_DEVICE]).toBe('1');

    await chooseTimeZone(workspace, ELSEWHERE);
    expect(followsDeviceTimeZone(workspace)).toBe(false);
    expect((await backend.settings()).timeZone).toBe(ELSEWHERE);
    expect((await backend.screenState())[FOLLOWS_DEVICE]).toBeUndefined();
  });

  it('stays as it was where the server refuses the change', async () => {
    const { workspace, backend } = await entered(ELSEWHERE);
    await syncDeviceTimeZone(workspace);
    backend.failNext('patchSettings', new BackendError(500));
    await chooseTimeZone(workspace, 'auto');
    expect(followsDeviceTimeZone(workspace)).toBe(false);
    expect(workspace.settings.timeZone).toBe(ELSEWHERE);
    expect((await backend.screenState())[FOLLOWS_DEVICE]).toBeUndefined();
  });

  describe('of a device that travels while the page is open', () => {
    afterEach(() => {
      vi.restoreAllMocks();
      Reflect.deleteProperty(document, 'visibilityState');
    });

    /** The page is shown again after it was hidden. */
    function pageIsShown(): void {
      Object.defineProperty(document, 'visibilityState', { value: 'visible', configurable: true });
      document.dispatchEvent(new Event('visibilitychange'));
      flushSync();
    }

    it('is told again to the server and to what shows it, for who follows the device', async () => {
      const { workspace, backend } = await entered('auto');
      workspace.entered = 'ready';
      browserTravelsTo('Asia/Seoul');
      const stop = shownFollowingDeviceTimeZone(workspace);
      // What the first entering does: the zone of the device is kept as the reader's.
      await vi.waitFor(async () => {
        expect((await backend.settings()).timeZone).toBe('Asia/Seoul');
      });
      expect(workspace.regional.timeZone).toBe('Asia/Seoul');
      expect(followsDeviceTimeZone(workspace)).toBe(true);

      browserTravelsTo('America/Lima');
      pageIsShown();
      await vi.waitFor(async () => {
        expect((await backend.settings()).timeZone).toBe('America/Lima');
      });
      expect(workspace.regional.timeZone).toBe('America/Lima');
      expect(followsDeviceTimeZone(workspace)).toBe(true);
      stop();
    });

    it('is told for a reader who chose Automatic once and has the zone of an earlier journey kept', async () => {
      const { workspace, backend } = await entered('Europe/Oslo', true);
      workspace.entered = 'ready';
      browserTravelsTo('Asia/Seoul');
      const stop = shownFollowingDeviceTimeZone(workspace);
      await vi.waitFor(async () => {
        expect((await backend.settings()).timeZone).toBe('Asia/Seoul');
      });
      browserTravelsTo('America/Lima');
      pageIsShown();
      await vi.waitFor(async () => {
        expect((await backend.settings()).timeZone).toBe('America/Lima');
      });
      expect(workspace.regional.timeZone).toBe('America/Lima');
      stop();
    });

    it('is told too where another reader of the zone read the journey first', async () => {
      const { workspace, backend } = await entered('auto');
      workspace.entered = 'ready';
      browserTravelsTo('Asia/Seoul');
      const stop = shownFollowingDeviceTimeZone(workspace);
      await vi.waitFor(async () => {
        expect((await backend.settings()).timeZone).toBe('Asia/Seoul');
      });

      // The device is in Lima. Before the page is shown again, a setting of another kind
      // is changed, and `regional` (a second reader of the zone) is worked out anew: it
      // reads the new zone first, and the sync, which read the old one, must still be told.
      browserTravelsTo('America/Lima');
      workspace.settings = { ...workspace.settings, hourCycle: 'h23' };
      expect(workspace.regional.hourCycle).toBe('h23');
      pageIsShown();
      await vi.waitFor(async () => {
        expect((await backend.settings()).timeZone).toBe('America/Lima');
      });
      expect(workspace.regional.timeZone).toBe('America/Lima');
      stop();
    });

    it('leaves a zone picked by hand where it is, wherever the device goes', async () => {
      const { workspace, backend } = await entered('Europe/Oslo');
      workspace.entered = 'ready';
      browserTravelsTo('Asia/Seoul');
      const stop = shownFollowingDeviceTimeZone(workspace);
      await vi.waitFor(() => {
        expect(followsDeviceTimeZone(workspace)).toBe(false);
      });
      browserTravelsTo('America/Lima');
      pageIsShown();
      await new Promise((resolve) => setTimeout(resolve, 20));
      expect((await backend.settings()).timeZone).toBe('Europe/Oslo');
      expect(workspace.regional.timeZone).toBe('Europe/Oslo');
      stop();
    });
  });
});
