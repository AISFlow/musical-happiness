/**
 * How the reader's text is set on this device: a serif face or the sans of the app,
 * and the larger size (with the wider measure, 56rem, so that a line keeps about as
 * many words). Kept in this browser alone; nothing of it goes to the server.
 */
import { readStoredJson, writeStored } from '$lib/device-storage.ts';

export interface Typography {
  serif: boolean;
  large: boolean;
}

const KEY = 'fvoci:reader-typography';

export function readTypography(): Typography {
  const kept = readStoredJson(KEY);
  if (typeof kept !== 'object' || kept === null) return { serif: false, large: false };
  const { serif, large } = kept as Record<string, unknown>;
  return { serif: serif === true, large: large === true };
}

export function writeTypography(typography: Typography): void {
  writeStored(KEY, JSON.stringify(typography));
}
