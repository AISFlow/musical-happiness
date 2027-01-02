<!--
  What came of the last import into the workspace (`ArchiveImportSection.svelte`): a
  structured summary with created counts, skipped/warning details and direct links to newly
  created boards or wikis, and the members left out. Its two notices are there before they
  say anything.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { ContainerPlace } from '$lib/logic/urls.ts';
  import type { Container } from '$lib/logic/wire.ts';
  import type { ImportSummary } from '$lib/state/import-types.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  interface Props {
    workspace: Workspace;
    workspaceName: string;
    summary: ImportSummary | undefined;
    containerHref: ((container: ContainerPlace) => string) | undefined;
    onOpenContainer: ((container: ContainerPlace) => void) | undefined;
  }

  let { workspace, workspaceName, summary, containerHref, onOpenContainer }: Props = $props();

  const leftOutCount = $derived(summary?.membersLeftOut ?? 0);

  const createdContainers = $derived(
    (summary?.containerIds ?? [])
      .map((id) => workspace.containers.find((one) => one.id === id))
      .filter((one): one is Container => one !== undefined),
  );

  /** What an import made, in the order it is said, and how each count is said. */
  const COUNTED = [
    ['boards', (count: number) => m.shell_import_count_boards({ count })],
    ['wikis', (count: number) => m.shell_import_count_wikis({ count })],
    ['courses', (count: number) => m.shell_import_count_courses({ count })],
    ['journals', (count: number) => m.shell_import_count_journals({ count })],
    ['cards', (count: number) => m.shell_import_count_cards({ count })],
    ['pages', (count: number) => m.shell_import_count_pages({ count })],
    ['units', (count: number) => m.shell_import_count_units({ count })],
    ['entries', (count: number) => m.shell_import_count_entries({ count })],
    ['journalEntries', (count: number) => m.shell_import_count_journal_entries({ count })],
    ['comments', (count: number) => m.shell_import_count_comments({ count })],
    ['files', (count: number) => m.shell_import_count_files({ count })],
  ] as const;

  const countBadges = $derived.by(() => {
    const counts = summary?.imported;
    if (!counts) return [];
    return COUNTED.filter(([key]) => (counts[key] ?? 0) > 0).map(([key, label]) => ({
      key,
      label: label(counts[key] ?? 0),
    }));
  });

  const hasSummaryCard = $derived(
    summary !== undefined &&
      (countBadges.length > 0 ||
        createdContainers.length > 0 ||
        summary.skipped.length > 0 ||
        summary.warnings.length > 0 ||
        (summary.warningsOmitted ?? 0) > 0),
  );

  function openCreated(event: MouseEvent, { id, workspaceId, kind }: Container): void {
    if (!onOpenContainer) return;
    if (event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) {
      return;
    }
    event.preventDefault();
    onOpenContainer({ id, workspaceId, kind });
  }
</script>

{#if hasSummaryCard && summary}
  <div class="grid gap-2.5 rounded-md border bg-muted/30 p-3 text-xs" data-testid="import-summary">
    <div class="flex items-center justify-between gap-2">
      <span class="font-medium text-foreground">{m.shell_import_summary_title()}</span>
      <span class="rounded bg-muted px-1.5 py-0.5 text-[11px] text-muted-foreground uppercase">
        {summary.format}
      </span>
    </div>

    {#if countBadges.length > 0}
      <ul class="flex flex-wrap gap-1.5" data-testid="import-counts">
        {#each countBadges as badge (badge.key)}
          <li
            class="rounded bg-background px-2 py-0.5 font-medium text-foreground shadow-xs ring-1 ring-border"
            data-import-count={badge.key}
          >
            {badge.label}
          </li>
        {/each}
      </ul>
    {/if}

    {#if createdContainers.length > 0}
      <div class="grid gap-1" data-testid="import-created-links">
        <span class="text-muted-foreground">{m.shell_import_created_heading()}</span>
        <ul class="flex flex-wrap gap-1.5">
          {#each createdContainers as container (container.id)}
            {@const place = {
              id: container.id,
              workspaceId: container.workspaceId,
              kind: container.kind,
            }}
            <li>
              {#if containerHref}
                <a
                  href={containerHref(place)}
                  class="inline-flex items-center rounded border bg-background px-2 py-1 font-medium text-primary underline-offset-2 hover:underline"
                  data-testid="import-created-link"
                  onclick={(event) => {
                    openCreated(event, container);
                  }}
                >
                  {container.title}
                </a>
              {:else if onOpenContainer}
                <button
                  type="button"
                  class="inline-flex items-center rounded border bg-background px-2 py-1 font-medium text-primary underline-offset-2 hover:underline"
                  data-testid="import-created-link"
                  onclick={(event) => {
                    openCreated(event, container);
                  }}
                >
                  {container.title}
                </button>
              {:else}
                <span
                  class="inline-flex items-center rounded border bg-background px-2 py-1 font-medium"
                >
                  {container.title}
                </span>
              {/if}
            </li>
          {/each}
        </ul>
      </div>
    {/if}

    {#if summary.skipped.length > 0}
      <details class="rounded border bg-background/80 p-2" data-testid="import-skipped">
        <summary class="cursor-pointer font-medium text-foreground">
          {m.shell_import_skipped_summary({ count: summary.skipped.length })}
        </summary>
        <ul class="mt-1.5 grid max-h-40 gap-1 overflow-y-auto text-muted-foreground">
          {#each summary.skipped as entry, index (`${index}:${entry.code}:${entry.item}`)}
            <li class="break-words">
              <span class="font-medium text-foreground">{entry.item}</span>: {entry.reason}
            </li>
          {/each}
        </ul>
      </details>
    {/if}

    {#if summary.warnings.length > 0}
      <details class="rounded border bg-background/80 p-2" data-testid="import-warnings">
        <summary class="cursor-pointer font-medium text-foreground">
          {m.shell_import_warnings_summary({ count: summary.warnings.length })}
        </summary>
        <ul class="mt-1.5 grid max-h-40 gap-1 overflow-y-auto text-muted-foreground">
          {#each summary.warnings as entry, index (`${index}:${entry.code}:${entry.item}`)}
            <li class="break-words">
              <span class="font-medium text-foreground">{entry.item}</span>: {entry.reason}
            </li>
          {/each}
        </ul>
      </details>
    {/if}

    {#if (summary.warningsOmitted ?? 0) > 0}
      <p class="text-muted-foreground" data-testid="import-warnings-omitted">
        {m.shell_import_warnings_omitted({ count: summary.warningsOmitted ?? 0 })}
      </p>
    {/if}
  </div>
{/if}

<!-- Present before it says anything, so that what it says is announced. -->
<p role="status" class="sr-only" data-testid="import-status">
  {#if hasSummaryCard && summary}
    {m.shell_import_summary_title()}{#if countBadges.length > 0}: {countBadges
        .map((badge) => badge.label)
        .join(', ')}{/if}
  {/if}
</p>
<p role="status" class={leftOutCount > 0 ? 'text-xs' : 'sr-only'} data-testid="import-left-out">
  {#if leftOutCount > 0}{m.shell_import_left_out({
      count: leftOutCount,
      workspace: workspaceName,
    })}{/if}
</p>
