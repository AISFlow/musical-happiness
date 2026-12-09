/**
 * Shell context for opening the Soft-Landing Migration Wizard Hub (`/w/{workspaceId}/migrate`)
 * from Workspace Settings (`ArchiveImportSection`) or an empty workspace (`WorkspaceStart`)
 * without adding props through `AppShell` and `SettingsDialog`.
 */
import { createContext } from 'svelte';

export interface MigrationOpener {
  /** Returns the canonical `/w/{workspaceId}/migrate` href when an active workspace exists. */
  readonly href: () => string | undefined;
  /** Closes any open settings dialog and navigates to `/w/{workspaceId}/migrate`. */
  readonly open: () => void;
}

const [getOpener, setOpener, hasOpener] = createContext<MigrationOpener>();

export function provideMigrationOpener(opener: MigrationOpener): void {
  setOpener(opener);
}

export function migrationOpener(): MigrationOpener | undefined {
  return hasOpener() ? getOpener() : undefined;
}
