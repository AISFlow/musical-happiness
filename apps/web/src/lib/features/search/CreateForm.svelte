<!--
  The fields of a card, a page of a wiki, an entry of a journal or an expense
  of a trip, in the palette: where it goes, what it is called, and the little
  else it needs. Enter in a field makes it, but never the Enter that ends a
  syllable an input method is putting together; in the note Enter is a new
  line, and ⌘/Ctrl+Enter makes it. Backspace in an empty title goes back to the
  commands. Refused, what was typed stays, and why is said below it. While it is
  being made the fields only show what was sent: anything typed then would go
  with the answer.
-->
<script lang="ts">
  import { onDestroy } from 'svelte';

  import ArrowLeftIcon from '@lucide/svelte/icons/arrow-left';

  import { JOURNAL, TITLES, TRIP } from '$lib/api/contract-bounds.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { isComposing, primaryModifier } from '$lib/keys.ts';
  import type { CreateKind } from '$lib/logic/command-palette-create.ts';
  import type { Container } from '$lib/logic/wire.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Input } from '$lib/ui/input/index.js';

  import type { Made } from './palette-host.ts';
  import type { QuickCreate } from './quick-create.svelte.ts';

  interface Props {
    form: QuickCreate;
    titleOf: (container: Container) => string;
    onBack: () => void;
    /** Goes to what was made. */
    onOpen: (made: Made) => void;
  }

  let { form, titleOf, onBack, onOpen }: Props = $props();

  const uid = $props.id();
  const problemId = `${uid}-problem`;

  const HEADINGS: Record<CreateKind, () => string> = {
    card: m.command_new_card,
    page: m.command_new_page,
    journal_entry: m.command_new_entry,
    expense: m.command_new_expense,
  };
  const PLACES: Record<CreateKind, () => string> = {
    card: m.command_in_board,
    page: m.command_in_wiki,
    journal_entry: m.command_in_journal,
    expense: m.command_in_trip,
  };
  const TITLE_MAX: Record<CreateKind, number> = {
    card: TITLES.blockTitleMaxChars,
    page: TITLES.blockTitleMaxChars,
    journal_entry: JOURNAL.titleMaxChars,
    expense: TRIP.titleMaxChars,
  };

  const { kind } = $derived(form);

  const focused = (node: HTMLElement): void => {
    node.focus();
  };

  let left = false;
  onDestroy(() => {
    left = true;
  });

  /**
   * A page is made to be written: it is gone to at once, unless the reader went
   * back meanwhile, to something else. The rest say they were made.
   */
  async function submit(): Promise<void> {
    const made = await form.submit();
    if (made?.kind === 'page' && !left) onOpen(made);
  }

  function onkeydown(event: KeyboardEvent): void {
    // Safari ends the composition before its Enter comes: told by the key code alone.
    if (isComposing(event)) return;
    const at = event.target;
    if (event.key === 'Enter') {
      const writes = at instanceof HTMLTextAreaElement ? primaryModifier(event) : true;
      if (!writes || !(at instanceof HTMLTextAreaElement || at instanceof HTMLInputElement)) return;
      event.preventDefault();
      if (!event.repeat) void submit();
    } else if (event.key === 'Backspace' && !event.repeat && form.draft.title === '') {
      if (!(at instanceof HTMLInputElement) || at.dataset.testid !== 'create-title') return;
      event.preventDefault();
      onBack();
    }
  }
</script>

<div class="head">
  <Button
    variant="ghost"
    size="icon"
    class="roomy:size-touch"
    aria-label={m.command_back()}
    data-testid="create-back"
    onclick={onBack}
  >
    <ArrowLeftIcon aria-hidden="true" />
  </Button>
  <h2 class="text-sm font-medium">{HEADINGS[kind]()}</h2>
</div>

{#if form.made}
  {@const { made, title, place } = form.made}
  <div class="made" data-testid="create-made">
    <p role="status">{m.command_made({ title, place: titleOf(place) })}</p>
    <div class="acts">
      <Button
        variant="outline"
        class="roomy:min-h-touch"
        data-testid="create-another"
        onclick={() => {
          form.again();
        }}
      >
        {m.command_another()}
      </Button>
      <Button
        class="roomy:min-h-touch"
        data-testid="create-open"
        {@attach focused}
        onclick={() => {
          onOpen(made);
        }}
      >
        {m.command_open_made()}
      </Button>
    </div>
  </div>
{:else}
  <!-- Enter is taken in `onkeydown`, which knows an input method's own; a form's would not. -->
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class="fields" data-testid="create-form" data-kind={kind} {onkeydown}>
    <label class="field">
      <span>{PLACES[kind]()}</span>
      <select
        data-testid="create-target"
        value={form.targetId}
        disabled={form.busy}
        onchange={(event) => {
          form.choose(event.currentTarget.value);
        }}
      >
        {#each form.targets as target (target.id)}
          <option value={target.id}>{titleOf(target)}</option>
        {/each}
      </select>
    </label>
    <label class="field">
      <span>{m.command_title()}</span>
      <Input
        bind:value={form.draft.title}
        readonly={form.busy}
        maxlength={TITLE_MAX[kind]}
        autocomplete="off"
        enterkeyhint="done"
        aria-describedby={form.problem ? problemId : undefined}
        data-testid="create-title"
        {@attach focused}
      />
    </label>
    {#if kind === 'card' && form.hasDue}
      <label class="field">
        <span>{m.command_due()}</span>
        <Input
          type="date"
          bind:value={form.draft.date}
          readonly={form.busy}
          data-testid="create-date"
        />
      </label>
    {:else if kind === 'journal_entry'}
      <label class="field">
        <span>{m.command_note()}</span>
        <textarea
          rows="4"
          bind:value={form.draft.note}
          readonly={form.busy}
          data-testid="create-note"></textarea>
      </label>
    {:else if kind === 'expense'}
      <div class="sum">
        <label class="field">
          <span>{m.command_amount()}</span>
          <Input
            inputmode="decimal"
            autocomplete="off"
            bind:value={form.draft.amount}
            readonly={form.busy}
            data-testid="create-amount"
          />
        </label>
        <label class="field">
          <span>{m.command_currency()}</span>
          <Input
            autocomplete="off"
            autocapitalize="characters"
            maxlength={TRIP.currencyMaxChars}
            bind:value={
              () => form.draft.currency,
              (value: string) => {
                form.type('currency', value);
              }
            }
            readonly={form.busy}
            data-testid="create-currency"
          />
        </label>
      </div>
      <label class="field">
        <span>{m.command_day()}</span>
        <Input
          type="date"
          bind:value={
            () => form.draft.date,
            (value: string) => {
              form.type('date', value);
            }
          }
          readonly={form.busy}
          data-testid="create-date"
        />
      </label>
    {/if}
    {#if form.problem}
      <p class="problem" role="alert" id={problemId} data-testid="create-problem">{form.problem}</p>
    {/if}
    <div class="acts">
      <Button
        class="roomy:min-h-touch"
        aria-disabled={form.busy || undefined}
        data-testid="create-submit"
        onclick={() => void submit()}
      >
        {form.busy ? m.command_creating() : m.command_create()}
      </Button>
    </div>
  </div>
{/if}

<style>
  /* Its own rules, not the utilities': the boot's style sheet stays as it is. */
  .head {
    display: flex;
    align-items: center;
    gap: 0.25rem;
  }

  .fields,
  .made {
    display: grid;
    gap: 0.75rem;
    min-width: 0;
    min-height: 0;
    overflow-y: auto;
    /* Room for the ring of a field at the edge. */
    padding: 0.25rem;
  }

  .field {
    display: grid;
    gap: 0.25rem;
    min-width: 0;
    font-size: var(--text-sm);
  }

  .field > span {
    color: var(--muted-foreground);
  }

  /* A sum has the room; its currency is three letters. */
  .sum {
    display: grid;
    grid-template-columns: minmax(0, 2fr) minmax(5.5rem, 1fr);
    gap: 0.75rem;
  }

  /* As `<Input>` beside them; 16 px but beside a mouse, so that a phone does not zoom in. */
  select,
  textarea {
    width: 100%;
    min-width: 0;
    min-height: 2rem;
    padding: 0.25rem 0.625rem;
    border: 1px solid var(--input-border);
    border-radius: var(--radius-lg);
    background-color: transparent;
    color: var(--foreground);
    font-size: var(--text-base);
    outline: none;
  }

  textarea {
    resize: vertical;
  }

  select:focus-visible,
  textarea:focus-visible {
    border-color: var(--ring);
    box-shadow: 0 0 0 3px color-mix(in oklab, var(--ring) 50%, transparent);
  }

  @media (pointer: fine) and (min-width: 48rem) {
    select,
    textarea {
      font-size: var(--text-sm);
    }
  }

  /* Roomy as the `roomy:` variant is: the density chosen, or a finger where none is. */
  :global([data-density='comfortable']) .fields :global(:is(input, select)) {
    min-height: 2.75rem;
  }

  @media (pointer: coarse) {
    :global(html:not([data-density])) .fields :global(:is(input, select)) {
      min-height: 2.75rem;
    }
  }

  .problem {
    color: var(--destructive);
    font-size: var(--text-sm);
  }

  .made p {
    overflow-wrap: anywhere;
    font-size: var(--text-sm);
  }

  .acts {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: 0.5rem;
  }
</style>
