/**
 * What this browser keeps for the page: in `localStorage` (`'local'`, across
 * visits) or in `sessionStorage` (`'session'`, for the tab). Either may be
 * missing or refuse (storage turned off, a private window, a full quota, or
 * Safari with cookies blocked, where reading the property itself throws):
 * reading then finds nothing and writing answers that nothing was kept, and
 * the page goes on with what it holds for the visit.
 */
export type StorageArea = 'local' | 'session';

/** Per-frame in-memory storage used under Storybook so overview iframes never race or touch `/app` storage. */
const memoryStorage: Record<StorageArea, Map<string, string>> = {
  local: new Map(),
  session: new Map(),
};

function storageOf(area: StorageArea): Storage | undefined {
  try {
    return area === 'local' ? globalThis.localStorage : globalThis.sessionStorage;
  } catch {
    return undefined;
  }
}

/** What a look at a key found: its text, null when there is none; or a storage that cannot be read. */
export type StoredLook =
  { readonly ok: true; readonly text: string | null } | { readonly ok: false };

/** Looks at `key`, telling one that is not there from a storage that cannot be read. */
export function lookStored(key: string, area: StorageArea = 'local'): StoredLook {
  if (import.meta.env.STORYBOOK) return { ok: true, text: memoryStorage[area].get(key) ?? null };
  try {
    const storage = storageOf(area);
    return storage ? { ok: true, text: storage.getItem(key) } : { ok: false };
  } catch {
    return { ok: false };
  }
}

/** The text kept under `key`: null when there is none, or the storage cannot be read. */
export function readStored(key: string, area: StorageArea = 'local'): string | null {
  const look = lookStored(key, area);
  return look.ok ? look.text : null;
}

/** The JSON kept under `key`: undefined when there is none, it is no JSON, or the storage cannot be read. */
export function readStoredJson(key: string, area: StorageArea = 'local'): unknown {
  return parseStored(readStored(key, area));
}

/** The JSON of a text kept: undefined when there is none, or it is no JSON. */
export function parseStored(text: string | null): unknown {
  if (text === null) return undefined;
  try {
    return JSON.parse(text) as unknown;
  } catch {
    return undefined;
  }
}

/** Keeps `value` under `key`, or takes the key away (`null`). False when nothing was kept. */
export function writeStored(
  key: string,
  value: string | null,
  area: StorageArea = 'local',
): boolean {
  if (import.meta.env.STORYBOOK) {
    if (value === null) memoryStorage[area].delete(key);
    else memoryStorage[area].set(key, value);
    return true;
  }
  const storage = storageOf(area);
  try {
    if (value === null) storage?.removeItem(key);
    else storage?.setItem(key, value);
    return storage !== undefined;
  } catch {
    return false;
  }
}

/** The keys kept: none when the storage cannot be read. */
export function storedKeys(area: StorageArea = 'local'): string[] {
  if (import.meta.env.STORYBOOK) return [...memoryStorage[area].keys()];
  try {
    return Object.keys(storageOf(area) ?? {});
  } catch {
    return [];
  }
}

/** Takes away every key kept that `drops` says. */
export function forgetStored(drops: (key: string) => boolean, area: StorageArea = 'local'): void {
  for (const key of storedKeys(area)) if (drops(key)) writeStored(key, null, area);
}
