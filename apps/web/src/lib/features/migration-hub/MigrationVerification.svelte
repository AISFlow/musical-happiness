<!--
  What to check once an import is done, to be ticked off: the new spaces, the
  notices, and the authors in the new spaces, each where there is any; and the
  import as a file (migration-report.ts), a report with this list as it is
  ticked, or its figures for a spreadsheet.
  The ticks are for the visit: the report is what is kept of them.
-->
<script lang="ts">
  import DownloadIcon from '@lucide/svelte/icons/download';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { csvBlob } from '$lib/logic/csv.ts';
  import type { ContainerPlace } from '$lib/logic/urls.ts';
  import { fileName, saveBlob } from '$lib/save.ts';
  import type { CommitMigrationResponse } from '$lib/state/migration-types.ts';
  import { Button } from '$lib/ui/button/index.js';

  import {
    noticesOf,
    reportCsv,
    reportMarkdown,
    type Inspected,
    type ReportFacts,
  } from './migration-report.ts';

  interface Props {
    result: CommitMigrationResponse;
    /** The dry run the import was made from. */
    inspection: Inspected;
    /** Whether it went into the reader's own space, where every author is the reader. */
    ownSpace: boolean;
    workspaceId: string;
    workspaceName: string;
    containerHref: (place: ContainerPlace) => string;
  }

  let { result, inspection, ownSpace, workspaceId, workspaceName, containerHref }: Props = $props();

  const notices = $derived(noticesOf(result).length + (result.summary.warningsOmitted ?? 0));
  const lines = $derived.by(() => {
    const spaces = result.createdContainers.length;
    const authors = !ownSpace && spaces > 0 && inspection.detectedAuthors.length > 0;
    return [
      ...(spaces > 0 ? [{ id: 'spaces', text: m.migrate_check_spaces({ count: spaces }) }] : []),
      ...(notices > 0
        ? [{ id: 'notices', text: m.migrate_check_notices({ count: notices }) }]
        : []),
      ...(authors ? [{ id: 'authors', text: m.migrate_check_authors() }] : []),
    ];
  });
  let ticked = $state<Record<string, boolean>>({});

  function save(format: 'md' | 'csv'): void {
    const facts: ReportFacts = {
      result,
      ownSpace,
      inspectedModules: inspection.targetModules,
      workspaceName,
      addressOf: ({ id, kind }) =>
        new URL(containerHref({ id, workspaceId, kind }), location.href).href,
      checks: lines.map(({ id, text }) => ({ text, done: ticked[id] ?? false })),
      writtenAt: new Date(),
    };
    const blob =
      format === 'csv'
        ? csvBlob(reportCsv(facts))
        : new Blob([reportMarkdown(facts)], { type: 'text/markdown;charset=utf-8' });
    saveBlob(blob, fileName(`${m.migrate_report_title()} ${workspaceName}`, `.${format}`, 'FVOCI'));
  }
</script>

<div
  class="grid gap-2 border-t pt-4 text-xs"
  role="group"
  aria-label={m.migrate_check_heading()}
  data-testid="launchpad-checklist"
>
  {#if lines.length > 0}
    <h3 class="font-semibold text-foreground">{m.migrate_check_heading()}</h3>
    <ul class="grid">
      {#each lines as { id, text } (id)}
        <li>
          <label
            class="inline-flex min-h-touch cursor-pointer items-center gap-2.5 rounded-md px-2 py-1.5 text-foreground hover:bg-muted/40"
          >
            <input
              type="checkbox"
              class="accent-primary"
              data-testid="launchpad-check-{id}"
              checked={ticked[id] ?? false}
              onchange={(event) => {
                ticked[id] = event.currentTarget.checked;
              }}
            />
            <span>{text}</span>
          </label>
        </li>
      {/each}
    </ul>
  {/if}
  <div class="flex flex-wrap gap-2">
    {#each [{ format: 'md' as const, label: m.migrate_report_md() }, { format: 'csv' as const, label: m.migrate_report_csv() }] as { format, label } (format)}
      <Button
        variant="outline"
        class="min-h-touch"
        data-testid="launchpad-report-{format}"
        onclick={() => {
          save(format);
        }}
      >
        <DownloadIcon data-icon="inline-start" aria-hidden="true" />
        {label}
      </Button>
    {/each}
  </div>
</div>
