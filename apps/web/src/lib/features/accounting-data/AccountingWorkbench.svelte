<!--
  The accounting data workbench of a workspace: the service's release, presets and
  dictionary (left), the specification, its preview and its saving (centre), and the
  lineage of a value (right). Three panes where the screen is wide, two, then one, as it
  narrows. Its calls come with it (`load`); what it read is given up when it goes.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { Container } from '$lib/logic/wire.ts';
  import type { AccountingData } from '$lib/state/accounting-types.ts';
  import { Button } from '$lib/ui/button/index.js';

  import CatalogPane from './CatalogPane.svelte';
  import ExportForm from './ExportForm.svelte';
  import LineagePane from './LineagePane.svelte';
  import PreviewPane from './PreviewPane.svelte';
  import { problemText } from './problem-text.ts';
  import SpecBuilder from './SpecBuilder.svelte';
  import { AccountingWorkbench } from './workbench.svelte.ts';

  interface Props {
    workspaceId: string;
    /** The module's calls, fetched with their code. */
    load: () => Promise<AccountingData>;
    boards: readonly Container[];
    cardHref: (boardId: string, cardId: string) => string;
    onOpenCard?: (boardId: string, cardId: string) => void;
    /** Opens the academic studio on the rows of a preview, returning a problem code on failure. */
    openStudio: (csv: string, name: string) => string | undefined;
    /** Told when the module answers as gone (switched off, or closed to this session). */
    onGone?: () => void;
  }

  let { workspaceId, load, boards, cardHref, onOpenCard, openStudio, onGone }: Props = $props();

  let bench = $state.raw<AccountingWorkbench | undefined>();
  let unloaded = $state(false);

  $effect(() => {
    const asked = workspaceId;
    unloaded = false;
    bench = undefined;
    let gone = false;
    let made: AccountingWorkbench | undefined;
    load().then(
      (api) => {
        if (gone) return;
        made = new AccountingWorkbench(api, asked, () => onGone?.());
        bench = made;
        void made.load();
      },
      () => {
        if (!gone) unloaded = true;
      },
    );
    return () => {
      gone = true;
      made?.destroy();
    };
  });

  const status = $derived(bench?.status);
</script>

<div class="workbench" data-testid="accounting-workbench">
  <header class="grid gap-1">
    <h1 class="text-xl font-semibold">{m.accounting_title()}</h1>
    <p class="text-sm text-muted-foreground">{m.accounting_subtitle()}</p>
  </header>

  {#if unloaded}
    <p class="text-sm text-destructive" role="alert">{m.accounting_problem_failed()}</p>
  {:else if !bench || (bench.loading && (!status || (status.configured && Boolean(status.release) && !bench.dictionary)))}
    <div class="panes" role="status" data-testid="accounting-skeleton">
      <span class="sr-only">{m.accounting_loading()}</span>
      <div class="catalog grid animate-pulse gap-2 rounded-lg border p-3" aria-hidden="true">
        <div class="h-5 w-36 rounded bg-muted"></div>
        <div class="h-12 w-full rounded bg-muted/60"></div>
      </div>
      <div class="centre rounded-lg border p-4" aria-hidden="true">
        <div class="h-6 w-48 animate-pulse rounded bg-muted"></div>
        <div class="h-12 w-full animate-pulse rounded bg-muted/60"></div>
      </div>
      <div class="lineage grid animate-pulse gap-2 rounded-lg border p-3" aria-hidden="true">
        <div class="h-5 w-36 rounded bg-muted"></div>
        <div class="h-12 w-full rounded bg-muted/60"></div>
      </div>
    </div>
  {:else if bench.loadProblem}
    <div class="grid justify-items-start gap-2" role="alert">
      <p class="text-sm text-destructive">{problemText(bench.loadProblem)}</p>
      {#if bench.loadProblem.kind !== 'gone'}
        <Button variant="outline" onclick={() => void bench?.load()}>{m.accounting_retry()}</Button>
      {/if}
    </div>
  {:else if !status?.configured}
    <p class="text-sm text-muted-foreground" data-testid="accounting-not-configured">
      {m.accounting_not_configured()}
    </p>
  {:else if !status.release}
    <p class="text-sm text-muted-foreground" data-testid="accounting-no-release">
      {m.accounting_no_release()}
    </p>
  {:else}
    <div class="panes">
      <div class="catalog">
        <CatalogPane {bench} />
      </div>
      <div class="centre">
        <SpecBuilder {bench} />
        <PreviewPane {bench} {openStudio} />
        <ExportForm {bench} {boards} {cardHref} {onOpenCard} />
      </div>
      <div class="lineage">
        <LineagePane {bench} />
      </div>
    </div>
  {/if}
</div>

<style>
  .workbench {
    display: grid;
    align-content: start;
    gap: 1rem;
    height: 100%;
    min-height: 0;
    overflow: auto;
    padding: 1rem;
  }
  .panes {
    display: grid;
    gap: 1rem;
    grid-template-columns: minmax(0, 1fr);
    grid-template-areas: 'centre' 'lineage' 'catalog';
  }
  .catalog {
    grid-area: catalog;
    min-width: 0;
  }
  .centre {
    grid-area: centre;
    display: grid;
    align-content: start;
    gap: 1rem;
    min-width: 0;
  }
  .lineage {
    grid-area: lineage;
    min-width: 0;
  }
  /* Viewport queries, as wide as the app's sidebar leaves the page room for. */
  @media (min-width: 48rem) {
    .panes {
      grid-template-columns: 15rem minmax(0, 1fr);
      grid-template-areas: 'catalog centre' 'catalog lineage';
      align-items: start;
    }
  }
  @media (min-width: 80rem) {
    .panes {
      grid-template-columns: 15rem minmax(0, 1fr) 17rem;
      grid-template-areas: 'catalog centre lineage';
    }
    .catalog,
    .lineage {
      position: sticky;
      top: 0;
      max-block-size: calc(100dvh - 5rem);
      overflow-y: auto;
      overscroll-behavior: contain;
    }
  }
  @media (min-width: 90rem) {
    .workbench {
      padding: 1.25rem 1.5rem;
    }
    .panes {
      grid-template-columns: 17rem minmax(0, 1fr) 20rem;
      gap: 1.25rem;
    }
  }
  @media (min-width: 120rem) {
    .panes {
      grid-template-columns: 20rem minmax(0, 1fr) 24rem;
    }
  }
</style>
