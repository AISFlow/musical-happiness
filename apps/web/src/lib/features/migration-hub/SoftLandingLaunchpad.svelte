<!--
  Step 3 of the Soft-Landing Migration Wizard ("첫 3분 정착 런치패드"):
  direct 1-click links into every newly created Wiki or Board, source-tailored
  3-bullet workflow & shortcut tips, clean expandable summary/warnings, and a
  checklist of what to verify, with the report of it all to download
  (MigrationVerification.svelte).
-->
<script lang="ts">
  import ArrowRightIcon from '@lucide/svelte/icons/arrow-right';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { ContainerPlace } from '$lib/logic/urls.ts';
  import type {
    CommitMigrationResponse,
    CreatedMigrationContainer,
  } from '$lib/state/migration-types.ts';
  import { warningLine } from '$lib/state/spreadsheet-warning-words.ts';
  import { Button } from '$lib/ui/button/index.js';

  import { kindLabelOf, summaryCountBadges, tipsForBridgeKey } from './concept-bridge.ts';
  import type { Inspected } from './migration-report.ts';
  import MigrationVerification from './MigrationVerification.svelte';

  interface Props {
    workspaceId: string;
    /** The workspace's name, for whom an archive's members not in it were left out. */
    workspaceName: string;
    result: CommitMigrationResponse;
    /** The dry run it was made from, and whether it went into the reader's own space. */
    inspection: Inspected;
    ownSpace: boolean;
    containerHref: (place: ContainerPlace) => string;
    onOpenContainer: (place: ContainerPlace) => void;
    onImportAnother: () => void;
  }

  let {
    workspaceId,
    workspaceName,
    result,
    inspection,
    ownSpace,
    containerHref,
    onOpenContainer,
    onImportAnother,
  }: Props = $props();

  const uid = $props.id();
  const badges = $derived(summaryCountBadges(result.summary.imported));
  const hasBoards = $derived(result.createdContainers.some((c) => c.kind === 'board'));
  const tips = $derived(tipsForBridgeKey(result.conceptBridgeKey, hasBoards));

  function handleOpen(event: MouseEvent, item: CreatedMigrationContainer): void {
    if (event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) {
      return;
    }
    event.preventDefault();
    onOpenContainer({ id: item.id, workspaceId, kind: item.kind });
  }
</script>

<section
  class="grid gap-5 rounded-lg border bg-card p-5"
  aria-labelledby="{uid}-launchpad-title"
  data-testid="migration-launchpad"
>
  <div class="grid gap-1 border-b pb-3">
    <h2 id="{uid}-launchpad-title" class="text-base font-semibold text-foreground">
      {m.migrate_launchpad_title()}
    </h2>
    <p class="text-xs text-muted-foreground">
      {m.migrate_launchpad_subtitle({ product: result.sourceProduct })}
    </p>
  </div>

  {#if badges.length > 0}
    <ul class="flex flex-wrap gap-1.5 text-xs" data-testid="launchpad-counts">
      {#each badges as badge (badge.key)}
        <li class="rounded bg-muted px-2 py-0.5 font-medium text-foreground">
          {badge.label}
        </li>
      {/each}
    </ul>
  {/if}

  <div class="grid gap-2">
    <h3 class="text-xs font-semibold text-foreground">{m.migrate_launchpad_open_heading()}</h3>
    {#if result.createdContainers.length > 0}
      <ul class="divide-y border-y" data-testid="launchpad-containers">
        {#each result.createdContainers as item (item.id)}
          {@const place = { id: item.id, workspaceId, kind: item.kind }}
          <li>
            <a
              href={containerHref(place)}
              class="flex min-h-touch items-center justify-between gap-2 px-1 py-2 text-sm font-medium text-primary underline-offset-2 hover:underline"
              data-testid="launchpad-container-link"
              onclick={(event) => {
                handleOpen(event, item);
              }}
            >
              <span class="min-w-0 truncate">{item.title}</span>
              <span class="inline-flex shrink-0 items-center gap-1.5 text-xs text-muted-foreground">
                <span class="rounded bg-muted px-1.5 py-0.5">{kindLabelOf(item.kind)}</span>
                <ArrowRightIcon class="size-3.5 text-primary" aria-hidden="true" />
              </span>
            </a>
          </li>
        {/each}
      </ul>
    {:else}
      <p class="rounded-md bg-muted/30 p-3 text-xs text-muted-foreground">
        {m.migrate_launchpad_open_empty()}
      </p>
    {/if}
  </div>

  <div class="grid gap-2 rounded-md bg-muted/30 p-3.5 text-xs" data-testid="launchpad-tips">
    <h3 class="font-semibold text-foreground">{m.migrate_launchpad_tips_heading()}</h3>
    <ul class="grid gap-1.5 text-muted-foreground">
      {#each tips as tip, idx (`tip:${idx}`)}
        <li class="break-words" data-testid="launchpad-tip-item">• {tip}</li>
      {/each}
    </ul>
  </div>

  {#if result.summary.skipped.length > 0}
    <details class="border-t pt-3 text-xs" data-testid="launchpad-skipped">
      <summary
        class="flex min-h-9 cursor-pointer items-center font-medium text-foreground roomy:min-h-touch"
      >
        {m.shell_import_skipped_summary({ count: result.summary.skipped.length })}
      </summary>
      <ul class="mt-1.5 grid max-h-40 gap-1 overflow-y-auto text-muted-foreground">
        {#each result.summary.skipped as entry, idx (`${idx}:${entry.code}:${entry.item}`)}
          <li class="break-words">
            <span class="font-medium text-foreground">{entry.item}</span>: {entry.reason}
          </li>
        {/each}
      </ul>
    </details>
  {/if}

  {#if result.summary.warnings.length > 0}
    <details class="border-t pt-3 text-xs" data-testid="launchpad-warnings">
      <summary
        class="flex min-h-9 cursor-pointer items-center font-medium text-foreground roomy:min-h-touch"
      >
        {m.shell_import_warnings_summary({ count: result.summary.warnings.length })}
      </summary>
      <ul class="mt-1.5 grid max-h-40 gap-1 overflow-y-auto text-muted-foreground">
        {#each result.summary.warnings as entry, idx (`${idx}:${entry.code}:${entry.item}`)}
          <li class="break-words">
            {#if entry.spreadsheetWarning}
              {warningLine(entry.spreadsheetWarning)}
            {:else}
              <span class="font-medium text-foreground">{entry.item}</span>: {entry.reason}
            {/if}
          </li>
        {/each}
      </ul>
    </details>
  {/if}

  {#if (result.summary.warningsOmitted ?? 0) > 0}
    <p class="text-xs text-muted-foreground" data-testid="launchpad-warnings-omitted">
      {m.shell_import_warnings_omitted({ count: result.summary.warningsOmitted ?? 0 })}
    </p>
  {/if}

  {#if result.summary.membersLeftOut > 0}
    <p class="text-xs text-muted-foreground" data-testid="launchpad-left-out">
      {m.shell_import_left_out({
        count: result.summary.membersLeftOut,
        workspace: workspaceName,
      })}
    </p>
  {/if}

  <MigrationVerification
    {result}
    {inspection}
    {ownSpace}
    {workspaceId}
    {workspaceName}
    {containerHref}
  />

  <div class="flex flex-wrap justify-between gap-2 border-t pt-4">
    <Button
      variant="outline"
      class="min-h-touch"
      data-testid="launchpad-import-another"
      onclick={onImportAnother}
    >
      {m.migrate_another_button()}
    </Button>
  </div>
</section>
