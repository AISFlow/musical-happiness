/**
 * The time zone of who leaves it to follow the device ("Automatic").
 *
 * The server reckons the reader's days (a course's today and overdue, the hub
 * of today, the reminders) in `UserSettings.timeZone`, and in UTC while that
 * is `"auto"`. So the zone a reader follows the device for is the device's,
 * told to the server, and the choice itself is kept apart, in the state the
 * client keeps with the account (`FOLLOWS_DEVICE`): the settings show
 * "Automatic" still, and a device in another zone tells its own once it is
 * entered, and again while the page is open each time the device is found in another
 * (`followDeviceTimeZone`). A zone picked by hand is kept as it is, wherever the reader is.
 */
import { SvelteMap } from 'svelte/reactivity';

import { deviceTimeZone, setRegionalSettings } from '../regional.ts';

import { reactiveBrowserTimeZone } from './device-time-zone.svelte.ts';
import type { Workspace } from './workspace.svelte.ts';

/** The entry of the client's state that says the reader follows the device's time zone. */
export const FOLLOWS_DEVICE = 'timeZoneFollowsDevice';

/**
 * Whether the reader follows the device, as last read or chosen here, for each workspace (one for
 * the app). Made as the module loads, outside anything that reads it: state made while a derived
 * or a template runs is not a dependency of that run.
 */
const follows = new SvelteMap<Workspace, boolean>();
/**
 * The device's zone last told for each `Workspace` (undefined: the device said none): the
 * same zone is told once, so what another device tells meanwhile is not told back.
 */
const told = new WeakMap<Workspace, string | undefined>();

/** Whether the reader follows the device's time zone: chosen so, or never set. */
export function followsDeviceTimeZone(workspace: Workspace): boolean {
  return follows.get(workspace) === true || workspace.settings.timeZone === 'auto';
}

/**
 * Tells the server the device's zone where the reader follows it (chosen so,
 * or never set: then the choice is kept), once for each zone of the device
 * for each `Workspace`. Returns whether the settings were changed.
 */
export async function syncDeviceTimeZone(workspace: Workspace): Promise<boolean> {
  const zone = deviceTimeZone();
  if (!workspace.me?.id || (told.has(workspace) && told.get(workspace) === zone)) return false;
  told.set(workspace, zone);
  const { backend } = workspace;
  try {
    const unset = workspace.settings.timeZone === 'auto';
    // Known once read or chosen; the state kept with the account is read for the first time only.
    const following =
      unset || (follows.get(workspace) ?? (await backend.screenState())[FOLLOWS_DEVICE] === '1');
    follows.set(workspace, following);
    if (!following || zone === undefined || zone === workspace.settings.timeZone) return false;
    const saved = await backend.patchSettings({ timeZone: zone });
    if (unset) await backend.patchScreenState({ [FOLLOWS_DEVICE]: '1' });
    workspace.settings = saved;
    setRegionalSettings(saved);
    return true;
  } catch {
    // Non-fatal: e.g. a read-only backend; the settings stay as they are, quietly.
    return false;
  }
}

/**
 * While the component that calls it is shown, tells the server the device's zone as soon as the
 * workspace is ready and again each time the device is found in another (the page shown or
 * focused after the browser's zone changed): for who follows the device, the zone kept
 * (`UserSettings.timeZone`, which the server reckons the reader's days in) follows the traveller.
 * Call it while a component is set up, with the workspace as the component has it now.
 */
export function followDeviceTimeZone(workspace: () => Workspace): void {
  $effect(() => {
    // Read for the sake of this effect: it runs again where the device's zone is another.
    reactiveBrowserTimeZone();
    const current = workspace();
    if (current.entered === 'ready' && current.me) void syncDeviceTimeZone(current);
  });
}

/**
 * The reader picks a time zone: `'auto'` follows the device (its zone is told
 * to the server), another is kept as it is. Shown at once; a change refused
 * goes back and is told, as any change of the settings.
 */
export async function chooseTimeZone(workspace: Workspace, timeZone: string): Promise<void> {
  const before = follows.get(workspace) === true;
  const following = timeZone === 'auto';
  const wanted = following ? (deviceTimeZone() ?? 'auto') : timeZone;
  follows.set(workspace, following);
  await workspace.changeSettings({ timeZone: wanted });
  if (workspace.settings.timeZone !== wanted) {
    follows.set(workspace, before);
    return;
  }
  try {
    if (following) await workspace.backend.patchScreenState({ [FOLLOWS_DEVICE]: '1' });
    else if (before) await workspace.backend.patchScreenState({}, [FOLLOWS_DEVICE]);
  } catch (error) {
    workspace.report('save', error);
  }
}
