<!--
  Saves the cards the list shows as a file: for a spreadsheet, or for a calendar where one of
  them has a day to be on.
-->
<script lang="ts">
  import CalendarPlusIcon from '@lucide/svelte/icons/calendar-plus';
  import DownloadIcon from '@lucide/svelte/icons/download';
  import FileSpreadsheetIcon from '@lucide/svelte/icons/file-spreadsheet';

  import { loadModule } from '$lib/chunk-reload.svelte.ts';
  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import ActionMenu from '$lib/components/menu/ActionMenu.svelte';
  import type { MenuAction } from '$lib/components/menu/actions.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  import type { WorkFile, WorkFormat } from './my-work-save.ts';
  import { visitOf } from './my-work-visit.ts';

  let { workspace, file }: { workspace: Workspace; file: WorkFile } = $props();

  const dated = $derived(file.items.some(({ dueDay }) => dueDay !== undefined));
  const actions = $derived<MenuAction[]>([
    {
      id: 'csv',
      label: m['ViewHeader.export-csv'](),
      icon: FileSpreadsheetIcon,
      run: () => {
        save('csv');
      },
    },
    {
      id: 'ics',
      label: m.view_export_ics(),
      icon: CalendarPlusIcon,
      disabled: !dated,
      hint: dated ? undefined : m.my_work_due_none(),
      run: () => {
        save('ics');
      },
    },
  ]);

  /** The cards as they are at the press, whatever the list shows once the code for it is here. */
  function save(format: WorkFormat): void {
    const [asked, visit, failed] = [
      file,
      visitOf(workspace),
      (error: unknown) => {
        workspace.report('load', error);
      },
    ];
    void loadModule(() => import('./my-work-save.ts'), failed)
      .then((module) => module?.saveWork(workspace, visit, format, asked))
      .catch(failed);
  }
</script>

<ActionMenu title={m.my_work_export()} {actions}>
  {#snippet trigger(props: Record<string, unknown>)}
    <IconButton
      {...props}
      variant="quiet"
      label={m.my_work_export()}
      disabled={file.items.length === 0}
      data-testid="my-work-export"
    >
      <DownloadIcon aria-hidden="true" />
    </IconButton>
  {/snippet}
</ActionMenu>
