<!--
  Step 2 of the Soft-Landing Migration Wizard: read-only dry-run preview (detected format,
  destination modules, estimated item & attachment counts, warnings, duplicate toggle)
  and 2-column external author -> workspace member dropdown mapper (skipped cleanly in
  personal spaces and 1-member workspaces).
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type {
    MigrationWorkspaceMember,
    PreparedMigrationUpload,
  } from '$lib/state/migration-types.ts';
  import { warningLine } from '$lib/state/spreadsheet-warning-words.ts';
  import { Button } from '$lib/ui/button/index.js';

  import { moduleLabelOf } from './concept-bridge.ts';

  interface Props {
    prepared: PreparedMigrationUpload;
    ownSpace: boolean;
    members: readonly MigrationWorkspaceMember[];
    authorMap: Readonly<Record<string, string>>;
    skipDuplicates: boolean;
    keepScheduling: boolean;
    committing: boolean;
    onAuthorChange: (externalKey: string, memberId: string) => void;
    onSkipDuplicatesChange: (next: boolean) => void;
    onKeepSchedulingChange: (next: boolean) => void;
    onChangeFile: () => void;
    onCommit: () => void;
  }

  let {
    prepared,
    ownSpace,
    members,
    authorMap,
    skipDuplicates,
    keepScheduling,
    committing,
    onAuthorChange,
    onSkipDuplicatesChange,
    onKeepSchedulingChange,
    onChangeFile,
    onCommit,
  }: Props = $props();

  /** Author rows shown at a time: each lists every member, up to 200 rows of them. */
  const AUTHOR_ROWS = 20;

  const uid = $props.id();
  const inspection = $derived(prepared.inspection);
  let authorRows = $state(AUTHOR_ROWS);
  const shownAuthors = $derived(inspection.detectedAuthors.slice(0, authorRows));
  const showAuthorMapper = $derived(
    !ownSpace && members.length > 1 && inspection.detectedAuthors.length > 0,
  );

  function memberOptionLabel(member: MigrationWorkspaceMember): string {
    const base = member.displayName.trim() || member.username.trim();
    return member.username && member.displayName && member.displayName !== member.username
      ? `${base} (@${member.username})`
      : base;
  }
</script>

<section
  class="grid gap-5 rounded-lg border bg-card p-5"
  aria-labelledby="{uid}-preview-heading"
  data-testid="migration-preview-step"
>
  <div class="flex flex-wrap items-center justify-between gap-2 border-b pb-3">
    <div class="grid min-w-0 gap-0.5">
      <h2 id="{uid}-preview-heading" class="text-base font-semibold text-foreground">
        {m.migrate_preview_heading()}
      </h2>
      <p class="truncate text-xs text-muted-foreground" data-testid="migration-file-name">
        {prepared.fileName}
      </p>
    </div>
    <span
      class="rounded-md bg-muted px-2.5 py-1 text-xs font-medium text-foreground"
      data-testid="migration-detected-product"
    >
      {m.migrate_detected_badge({ product: inspection.sourceProduct })}
    </span>
  </div>

  <div class="grid gap-2.5 rounded-md bg-muted/30 p-3.5 text-xs">
    <div class="flex flex-wrap items-center justify-between gap-2">
      <span class="text-muted-foreground">{m.migrate_target_modules()}</span>
      <ul class="flex flex-wrap gap-1.5" data-testid="migration-target-modules">
        {#each inspection.targetModules as mod (mod)}
          <li class="rounded bg-background px-2 py-0.5 font-medium text-foreground">
            {moduleLabelOf(mod)}
          </li>
        {/each}
      </ul>
    </div>

    <div class="flex flex-wrap items-center justify-between gap-2 border-t pt-2">
      <span class="text-muted-foreground">{m.migrate_stat_items()}</span>
      <span
        class="font-semibold text-foreground tabular-nums"
        data-testid="migration-estimated-items"
      >
        {m.migrate_stat_items_value({ count: inspection.estimatedItems })}
      </span>
    </div>

    <div class="flex flex-wrap items-center justify-between gap-2 border-t pt-2">
      <span class="text-muted-foreground">{m.migrate_stat_attachments()}</span>
      <span
        class="font-semibold text-foreground tabular-nums"
        data-testid="migration-attachment-count"
      >
        {m.migrate_stat_attachments_value({ count: inspection.attachmentCount })}
      </span>
    </div>
  </div>

  <div class="grid gap-2 border-t pt-3">
    <label
      for="{uid}-skip-dup"
      class="inline-flex min-h-touch cursor-pointer items-center gap-2.5 rounded-md px-2 py-1.5 text-xs text-foreground hover:bg-muted/40"
    >
      <input
        id="{uid}-skip-dup"
        type="checkbox"
        class="accent-primary"
        checked={skipDuplicates}
        disabled={committing}
        data-testid="migration-skip-duplicates"
        onchange={(event) => {
          onSkipDuplicatesChange(event.currentTarget.checked);
        }}
      />
      <span>{m.migrate_skip_duplicates()}</span>
    </label>

    {#if inspection.detectedFormat === 'anki'}
      <label
        for="{uid}-keep-scheduling"
        class="inline-flex min-h-touch cursor-pointer items-center gap-2.5 rounded-md px-2 py-1.5 text-xs text-foreground hover:bg-muted/40"
      >
        <input
          id="{uid}-keep-scheduling"
          type="checkbox"
          class="accent-primary"
          checked={keepScheduling}
          disabled={committing}
          data-testid="migration-keep-scheduling"
          onchange={(event) => {
            onKeepSchedulingChange(event.currentTarget.checked);
          }}
        />
        <span>{m.migrate_keep_scheduling()}</span>
      </label>
    {/if}
  </div>

  {#if inspection.warnings.length > 0}
    <details class="border-t pt-3 text-xs" data-testid="migration-preview-warnings">
      <summary
        class="flex min-h-9 cursor-pointer items-center font-medium text-foreground roomy:min-h-touch"
      >
        {m.migrate_warnings_heading({ count: inspection.warnings.length })}
      </summary>
      <ul class="mt-1.5 grid max-h-40 gap-1 overflow-y-auto text-muted-foreground">
        {#each inspection.warnings as entry, idx (`${idx}:${entry.code}:${entry.item}`)}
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

  {#if showAuthorMapper}
    <div class="grid gap-3 border-t pt-4 text-xs" data-testid="migration-author-mapper">
      <div class="grid gap-0.5">
        <h3 class="font-semibold text-foreground">{m.migrate_authors_heading()}</h3>
        <p class="text-muted-foreground">{m.migrate_authors_hint()}</p>
      </div>

      <div
        class="hidden items-center gap-2 border-b pb-1.5 font-medium text-muted-foreground sm:flex"
      >
        <span class="flex-1">{m.migrate_authors_col_external()}</span>
        <span class="flex-1">{m.migrate_authors_col_member()}</span>
      </div>

      <div class="divide-y">
        {#each shownAuthors as author, idx (author.externalKey)}
          <div
            class="grid gap-2 py-2.5 sm:grid-cols-2 sm:items-center"
            data-testid="migration-author-row"
          >
            <label for="{uid}-author-{idx}" class="grid min-w-0 gap-0.5">
              <span class="truncate font-medium text-foreground">{author.displayName}</span>
              {#if author.email}
                <span class="truncate text-muted-foreground">{author.email}</span>
              {/if}
            </label>
            <select
              id="{uid}-author-{idx}"
              class="min-h-touch w-full min-w-0 rounded-md border border-input-border bg-background px-2 text-base text-foreground fine:md:text-sm"
              aria-label="{m.migrate_authors_col_member()}: {author.displayName}"
              value={authorMap[author.externalKey] ?? ''}
              disabled={committing}
              data-testid="migration-author-select"
              onchange={(event) => {
                onAuthorChange(author.externalKey, event.currentTarget.value);
              }}
            >
              <option value="">{m.migrate_authors_fallback()}</option>
              {#each members as member (member.id)}
                <option value={member.id}>{memberOptionLabel(member)}</option>
              {/each}
            </select>
          </div>
        {/each}
      </div>
      {#if inspection.detectedAuthors.length > shownAuthors.length}
        <div class="flex">
          <Button
            variant="outline"
            class="min-h-touch"
            data-testid="migration-authors-more"
            onclick={() => {
              authorRows += AUTHOR_ROWS;
            }}
          >
            {m.migrate_authors_more({
              count: inspection.detectedAuthors.length - shownAuthors.length,
            })}
          </Button>
        </div>
      {/if}
    </div>
  {/if}

  <div class="flex flex-wrap justify-between gap-2 border-t pt-4">
    <Button
      variant="outline"
      class="min-h-touch"
      disabled={committing}
      data-testid="migration-change-file"
      onclick={onChangeFile}
    >
      {m.migrate_change_file()}
    </Button>
    <Button
      class="min-h-touch"
      disabled={committing}
      data-testid="migration-commit-button"
      onclick={onCommit}
    >
      {committing ? m.migrate_committing() : m.migrate_commit_button()}
    </Button>
  </div>
</section>
