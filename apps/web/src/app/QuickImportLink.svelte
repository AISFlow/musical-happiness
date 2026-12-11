<!--
  A link from a module's own screen into the Migration Hub (`/w/{workspaceId}/migrate`)
  with the academic format it imports shown first: a course's Canvas · Moodle `.imscc`,
  the library's EndNote export, the flashcards' Anki deck. Nothing is drawn where no
  hub opens (no workspace, or a backend without migrations).
-->
<script lang="ts">
  import ArrowRightIcon from '@lucide/svelte/icons/arrow-right';

  import {
    focusNextMigration,
    type AcademicFormat,
  } from '$lib/features/migration-hub/migration-focus.ts';
  import { migrationOpener } from '$lib/features/shell/migration-opener.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';

  interface Props {
    format: AcademicFormat;
  }

  let { format }: Props = $props();

  const opener = migrationOpener();
  const href = $derived(opener?.href());
  const label = $derived(
    format === 'anki'
      ? m.migrate_quick_anki()
      : format === 'bibliography'
        ? m.migrate_quick_endnote()
        : m.migrate_quick_cartridge(),
  );
</script>

{#if opener && href}
  <a
    {href}
    class="inline-flex min-h-touch items-center gap-1.5 text-xs font-medium text-muted-foreground underline-offset-2 hover:text-foreground hover:underline"
    data-testid="quick-import-{format}"
    onclick={(event) => {
      if (event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) {
        return;
      }
      event.preventDefault();
      focusNextMigration(format);
      opener.open();
    }}
  >
    <span>{label}</span>
    <ArrowRightIcon class="size-3.5" aria-hidden="true" />
  </a>
{/if}
