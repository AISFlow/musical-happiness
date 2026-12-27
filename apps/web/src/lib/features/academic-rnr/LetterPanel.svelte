<!--
  The studio's letter tab: the particulars the response letter opens with
  (the journal, the manuscript's id and title, the round, a note to the
  editor) and its language, then the letter of the board's R&R items in
  their order, saved as LaTeX, Word, Hangul, Markdown or an HTML page made
  to be printed, that page printed at once, or its Markdown copied. The page
  lists the papers the letter cites, which the library is asked for at the
  press; where it cannot be, the page is made without them and that is said.
  Each item's comment, response and changes are read from its body
  (as last read); an item without a response says so in the letter.
-->
<script lang="ts">
  import { onDestroy } from 'svelte';

  import CopyIcon from '@lucide/svelte/icons/copy';
  import DownloadIcon from '@lucide/svelte/icons/download';
  import PrinterIcon from '@lucide/svelte/icons/printer';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Input } from '$lib/ui/input/index.js';
  import { Label } from '$lib/ui/label/index.js';
  import { Textarea } from '$lib/ui/textarea/index.js';

  import type { RnrEntry } from './coverage.ts';
  import type { References } from './export/html.ts';
  import {
    letterOf,
    ROUNDS,
    type Letter,
    type LetterLanguage,
    type Round,
  } from './export/letter.ts';
  import { FIELD } from './fields.ts';
  import {
    copyText,
    LETTER_FILES,
    letterHtml,
    letterMarkdown,
    saveLetter,
    type LetterFile,
  } from './output.ts';
  import { printHtml } from './print.ts';
  import { referencesOf } from './references.ts';
  import type { RnrStudio } from './studio.svelte.ts';

  interface Props {
    studio: RnrStudio;
    entries: readonly RnrEntry[];
    workspace: Workspace;
    onSaid: (text: string) => void;
  }

  let { studio, entries, workspace, onSaid }: Props = $props();

  const uid = $props.id();
  const letter = $derived(letterOf(entries, studio.meta));
  const unread = $derived(entries.filter((entry) => !entry.read).length);

  const FILES: Record<LetterFile, () => string> = {
    tex: m.rnr_letter_tex,
    docx: m.rnr_letter_docx,
    hwpx: m.rnr_letter_hwpx,
    md: m.rnr_letter_md,
    html: m.rnr_letter_html,
  };

  const ROUND_NAMES: Record<Round, () => string> = {
    1: m.rnr_round_1,
    2: m.rnr_round_2,
    3: m.rnr_round_3,
    4: m.rnr_round_4,
  };

  /** The page to print is being made: its papers are asked for. */
  let making = $state(false);
  const closed = new AbortController();
  let removePrinted: (() => void) | undefined;
  onDestroy(() => {
    closed.abort();
    removePrinted?.();
  });

  /**
   * Has `make` make something of the letter as it is now, with the papers it cites; says what
   * is missing. Its particulars are copied: they can be edited while the papers are asked for.
   */
  async function withReferences(
    make: (made: Letter, references: References) => string,
  ): Promise<void> {
    if (making) return;
    making = true;
    const made = letterOf(entries, { ...studio.meta });
    let references: References = new Map();
    let missing = '';
    try {
      const cited = await referencesOf(
        made,
        workspace.backend,
        workspace.info?.id ?? '',
        closed.signal,
      );
      ({ references } = cited);
      if (cited.unknown.length > 0) {
        missing = m.rnr_letter_references_unknown({ keys: cited.unknown.join(', ') });
      }
    } catch {
      missing = m.rnr_letter_references_failed();
    }
    making = false;
    if (!closed.signal.aborted) {
      onSaid([make(made, references), missing].filter((part) => part !== '').join(' '));
    }
  }

  function save(kind: LetterFile): void {
    if (kind !== 'html') {
      onSaid(m.rnr_letter_saved({ name: saveLetter(kind, letter) }));
      return;
    }
    void withReferences((made, references) =>
      m.rnr_letter_saved({ name: saveLetter(kind, made, references) }),
    );
  }

  function print(): void {
    void withReferences((made, references) => {
      removePrinted?.();
      removePrinted = printHtml(letterHtml(made, references));
      return '';
    });
  }

  async function copy(): Promise<void> {
    const copied = await copyText(letterMarkdown(letter));
    onSaid(copied ? m.rnr_letter_copied() : m.rnr_letter_copy_failed());
  }
</script>

<div class="grid min-w-0 gap-4">
  <div class="grid min-w-0 gap-3 sm:grid-cols-2">
    <div class="grid gap-1.5">
      <Label for="{uid}-journal">{m.rnr_meta_journal()}</Label>
      <Input
        id="{uid}-journal"
        bind:value={studio.meta.journal}
        maxlength={200}
        autocomplete="off"
        class="text-base roomy:h-touch"
        data-testid="rnr-meta-journal"
      />
    </div>
    <div class="grid gap-1.5">
      <Label for="{uid}-id">{m.rnr_meta_manuscript_id()}</Label>
      <Input
        id="{uid}-id"
        bind:value={studio.meta.manuscriptId}
        maxlength={100}
        autocomplete="off"
        class="text-base roomy:h-touch"
        data-testid="rnr-meta-id"
      />
    </div>
    <div class="grid gap-1.5 sm:col-span-2">
      <Label for="{uid}-title">{m.rnr_meta_manuscript_title()}</Label>
      <Input
        id="{uid}-title"
        bind:value={studio.meta.manuscriptTitle}
        maxlength={500}
        autocomplete="off"
        class="text-base roomy:h-touch"
        data-testid="rnr-meta-title"
      />
    </div>
    <div class="grid gap-1.5">
      <Label for="{uid}-round">{m.rnr_meta_round()}</Label>
      <select
        id="{uid}-round"
        class={FIELD}
        bind:value={
          () => String(studio.meta.round),
          (value: string) => (studio.meta.round = Number(value) as Round)
        }
        data-testid="rnr-meta-round"
      >
        {#each ROUNDS as round (round)}
          <option value={String(round)}>{ROUND_NAMES[round]()}</option>
        {/each}
      </select>
    </div>
    <div class="grid gap-1.5">
      <Label for="{uid}-language">{m.rnr_meta_language()}</Label>
      <select
        id="{uid}-language"
        class={FIELD}
        bind:value={
          () => studio.meta.language, (value: LetterLanguage) => (studio.meta.language = value)
        }
        data-testid="rnr-meta-language"
      >
        <option value="ko">{m.rnr_language_ko()}</option>
        <option value="en">{m.rnr_language_en()}</option>
      </select>
    </div>
    <div class="grid gap-1.5 sm:col-span-2">
      <Label for="{uid}-opening">{m.rnr_meta_opening()}</Label>
      <Textarea
        id="{uid}-opening"
        bind:value={studio.meta.opening}
        rows={3}
        maxlength={5000}
        class="max-h-40"
        placeholder={m.rnr_meta_opening_placeholder()}
        data-testid="rnr-meta-opening"
      />
    </div>
  </div>

  {#if entries.length === 0}
    <p class="text-sm text-muted-foreground">{m.rnr_matrix_empty()}</p>
  {:else}
    <p class="text-sm text-muted-foreground" data-testid="rnr-letter-summary">
      {m.rnr_letter_summary({ count: entries.length })}
    </p>
    {#if unread > 0}
      <p class="text-sm text-muted-foreground">{m.rnr_letter_unread({ count: unread })}</p>
    {/if}
    <div class="flex flex-wrap gap-2">
      {#each LETTER_FILES as kind (kind)}
        <Button
          variant={kind === 'tex' ? 'default' : 'outline'}
          class="roomy:min-h-touch"
          aria-busy={kind === 'html' && making ? true : undefined}
          data-testid="rnr-save-{kind}"
          onclick={() => {
            save(kind);
          }}
        >
          <DownloadIcon />
          {FILES[kind]()}
        </Button>
      {/each}
      <Button
        variant="outline"
        class="roomy:min-h-touch"
        aria-busy={making ? true : undefined}
        data-testid="rnr-print"
        onclick={print}
      >
        <PrinterIcon />
        {m.rnr_letter_print()}
      </Button>
      <Button
        variant="ghost"
        class="roomy:min-h-touch"
        data-testid="rnr-copy-md"
        onclick={() => void copy()}
      >
        <CopyIcon />
        {m.rnr_letter_copy()}
      </Button>
    </div>
  {/if}
</div>
