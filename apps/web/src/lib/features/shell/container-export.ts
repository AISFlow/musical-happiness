/**
 * Saving a board, a wiki, a course or a diary from the sidebar, apart from
 * the list, which is long: as an archive (`.fvoci`), which an import makes
 * again whole, or as Markdown files (`.zip`), for another tool; a wiki also
 * as an Obsidian vault (`.zip`), its pages notes with their front matter and
 * their links by title. A trip has none: its plan is not blocks, and it is
 * saved by its own exports.
 */
import DownloadIcon from '@lucide/svelte/icons/download';
import FileTextIcon from '@lucide/svelte/icons/file-text';
import GemIcon from '@lucide/svelte/icons/gem';
import UploadIcon from '@lucide/svelte/icons/upload';

import { loadModule } from '$lib/chunk-reload.svelte.ts';
import type { MenuAction } from '$lib/components/menu/actions.ts';
import { m } from '$lib/i18n/paraglide/messages.js';
import type { Container } from '$lib/logic/wire.ts';
import { isGuest } from '$lib/state/people.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

/** Saves an archive of the container, once it has all arrived. */
async function exportContainer(workspace: Workspace, containerId: string): Promise<void> {
  const save = await loadModule(
    () => import('$lib/save.ts'),
    (error) => {
      workspace.report('load', error);
    },
  );
  if (!save) return;
  const archive = await workspace.exportContainer(containerId);
  if (archive) save.saveBlob(archive.bytes, archive.name);
}

/** Saves the container's Markdown files, once they have all arrived. */
async function exportMarkdown(workspace: Workspace, containerId: string): Promise<void> {
  const { transfers, backend, containers } = workspace;
  const loaded = await loadModule(
    () => Promise.all([import('$lib/state/workspace-sync.ts'), import('$lib/save.ts')]),
    (error) => {
      workspace.report('load', error);
    },
  );
  if (!loaded) return;
  const [{ exportContainerMarkdown }, { saveBlob }] = loaded;
  const zip = await exportContainerMarkdown(transfers, backend, containers, containerId);
  if (zip) saveBlob(zip.bytes, zip.name);
}

/** Saves the wiki as an Obsidian vault, once it has all arrived. */
async function exportVault(workspace: Workspace, wikiId: string): Promise<void> {
  const { transfers, backend, containers } = workspace;
  const vault = backend.knowledge?.exportVault;
  if (!vault) return;
  const title = containers.find((one) => one.id === wikiId)?.title ?? '';
  const save = await loadModule(
    () => import('$lib/save.ts'),
    (error) => {
      workspace.report('load', error);
    },
  );
  if (!save) return;
  const zip = await transfers.run('export', `vault ${wikiId}`, title, (options) =>
    vault(wikiId, options),
  );
  if (zip) save.saveBlob(zip.bytes, zip.name);
}

/** Asks for a vault's ZIP, and brings it in as a wiki of its own. */
function importVault(workspace: Workspace): void {
  const field = document.createElement('input');
  field.type = 'file';
  field.accept = '.zip,application/zip';
  field.hidden = true;
  // In the page while it is open, as WebKit wants of a field it opens a chooser for.
  document.body.append(field);
  field.addEventListener(
    'change',
    () => {
      const file = field.files?.[0];
      field.remove();
      if (file) void workspace.importArchive(file, 'obsidian');
    },
    { once: true },
  );
  field.addEventListener('cancel', () => {
    field.remove();
  });
  field.click();
}

/**
 * The entries of a container's menu that save it, under a heading of what it
 * is: a guest's too. Markdown only where the backend writes it, and none for
 * a trip, which the server does not archive.
 */
export function exportActions(
  workspace: Workspace,
  container: Pick<Container, 'id' | 'kind'>,
  separated = false,
): MenuAction[] {
  const { id: containerId, kind } = container;
  if (kind === 'trip') return [];
  const heading = {
    board: m.shell_export_board,
    wiki: m.shell_export_wiki,
    diary: m.shell_export_diary,
    journal: m.shell_export_journal,
    course: m.shell_export_course,
  }[kind]();
  const archive: MenuAction = {
    id: 'export',
    label: m.shell_export_fvoci(),
    heading,
    icon: DownloadIcon,
    separated,
    run: () => void exportContainer(workspace, containerId),
  };
  const wiki = kind === 'wiki' && workspace.backend.knowledge !== undefined;
  const vault: MenuAction[] = [
    ...(wiki && workspace.backend.knowledge.exportVault
      ? [
          {
            id: 'export-vault',
            label: m.shell_export_vault(),
            icon: GemIcon,
            run: () => void exportVault(workspace, containerId),
          },
        ]
      : []),
    ...(wiki && !isGuest(workspace)
      ? [
          {
            id: 'import-vault',
            label: m.shell_import_vault(),
            icon: UploadIcon,
            run: () => {
              importVault(workspace);
            },
          },
        ]
      : []),
  ];
  if (!workspace.backend.markdown) return [archive, ...vault];
  return [
    archive,
    {
      id: 'export-markdown',
      label: m.shell_export_markdown(),
      icon: FileTextIcon,
      run: () => void exportMarkdown(workspace, containerId),
    },
    ...vault,
  ];
}
