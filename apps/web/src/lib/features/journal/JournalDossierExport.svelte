<!-- Saves the entries the timeline shows as a file: a dossier to read, or an index for a spreadsheet. -->
<script lang="ts">
  import DownloadIcon from '@lucide/svelte/icons/download';

  import { loadModule } from '$lib/chunk-reload.svelte.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { DeviceToday } from '$lib/state/device-today.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';

  import type { DossierFormat } from './journal-dossier-save.ts';
  import type { JournalView } from './journal-view.svelte.ts';

  let { view }: { view: JournalView } = $props();

  const today = new DeviceToday(() => view.journal.workspace.regional.timeZone);

  /** The entries as they are at the press, whatever the timeline shows once they are read. */
  async function save(format: DossierFormat): Promise<void> {
    const made = view;
    const { journal, shown, filter } = made;
    const asked = {
      journal,
      entries: shown,
      filter,
      month: journal.monthFilter,
      isPartial: journal.hasMore,
      date: today.date,
      signal: view.signal,
    };
    const failed = (error: unknown): void => {
      journal.workspace.report('load', error);
    };
    made.saving = true;
    try {
      const module = await loadModule(() => import('./journal-dossier-save.ts'), failed);
      await module?.saveDossier(format, asked);
    } catch (error) {
      failed(error);
    } finally {
      made.saving = false;
    }
  }
</script>

{#snippet button(format: DossierFormat, label: string)}
  <Button
    variant="outline"
    size="sm"
    class="roomy:min-h-touch"
    disabled={view.saving || !view.isSettled || view.shown.length === 0}
    data-testid="journal-export-{format}"
    onclick={() => void save(format)}
  >
    <DownloadIcon class="size-3.5" aria-hidden="true" />
    {label}
  </Button>
{/snippet}

<div
  class="flex shrink-0 flex-wrap items-center gap-1.5 border-t p-3"
  role="group"
  aria-label={m.journal_dossier_export()}
>
  <p class="w-full text-xs text-muted-foreground">
    {m.journal_dossier_entries({ count: view.shown.length })}
    {#if view.journal.hasMore}· {m.journal_filter_partial()}{/if}
    <span role="status">{view.saving ? m.journal_filter_reading() : ''}</span>
  </p>
  {@render button('md', m.journal_dossier_markdown())}
  {@render button('csv', m.journal_dossier_csv())}
</div>
