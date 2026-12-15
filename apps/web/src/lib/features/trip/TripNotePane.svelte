<!--
  One note of a trip: its title and day, the way between the places it names,
  and its body: edited together in its room where the page gives it (`body`,
  the reader's trip), else shown as it was read (a trip read by its link). An
  editor renames the note, sets its day, and deletes it once that is confirmed.
-->
<script lang="ts">
  import CarIcon from '@lucide/svelte/icons/car';
  import FootprintsIcon from '@lucide/svelte/icons/footprints';
  import PlaneIcon from '@lucide/svelte/icons/plane';
  import ShipIcon from '@lucide/svelte/icons/ship';
  import TrainFrontIcon from '@lucide/svelte/icons/train-front';
  import Trash2Icon from '@lucide/svelte/icons/trash-2';
  import type { Snippet } from 'svelte';

  import ConfirmDialog from '$lib/components/confirm/ConfirmDialog.svelte';
  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import BodyView from '$lib/editor/BodyView.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { TripDaySummary, TripNote } from '$lib/state/trip-types.ts';
  import type { TripStore } from '$lib/state/trip.svelte.ts';

  import { circled, duration, km } from './trip-format.ts';

  interface Props {
    note: TripNote;
    /** What the note is called: its title, or the name of an untitled day. */
    name: string;
    day?: TripDaySummary | undefined;
    edit?: TripStore | undefined;
    /** The body open in the note's room; none where it is shown as read. */
    body?: Snippet | undefined;
    /** Deletes the note; none where it may not be (the last note, a reader). */
    onDelete?: (() => void) | undefined;
  }

  let { note, name, day, edit, body, onDelete }: Props = $props();

  let deleting = $state(false);

  const canEdit = $derived(edit?.canEdit ?? false);

  function rename(input: HTMLInputElement): void {
    const next = input.value.trim();
    // A day's title cleared gives it back the name the reader's language gives a day.
    if (!edit || (!next && note.sectionKind !== 'day')) {
      input.value = note.title;
      return;
    }
    if (next === note.title) {
      input.value = note.title;
      return;
    }
    // dropped: the store keeps a refusal in `problem`, which the trip's head shows, and puts the note back
    void edit.patchNote(note.id, { title: next }).catch(() => undefined);
  }

  function redate(date: string): void {
    if (!edit || (note.dayDate ?? '') === date) return;
    // dropped: the store keeps a refusal in `problem`, which the trip's head shows, and puts the note back
    void edit.patchNote(note.id, { dayDate: date || null }).catch(() => undefined);
  }
</script>

<article class="note-pane" data-testid="trip-note" data-note={note.id}>
  <header class="note-head">
    {#if canEdit}
      <input
        class="note-title-input"
        aria-label={m.trip_note_title()}
        data-testid="trip-note-title"
        value={note.title}
        placeholder={name}
        onchange={(event) => {
          rename(event.currentTarget);
        }}
        onkeydown={(event) => {
          if (event.key === 'Enter') event.currentTarget.blur();
        }}
      />
    {:else}
      <h2 class="note-title" data-testid="trip-note-title">{name}</h2>
    {/if}
    {#if note.sectionKind === 'day'}
      {#if canEdit}
        <input
          type="date"
          class="note-date"
          aria-label={m.trip_note_day()}
          data-testid="trip-note-day"
          value={note.dayDate ?? ''}
          onchange={(event) => {
            redate(event.currentTarget.value);
          }}
        />
      {:else if note.dayDate}
        <span class="note-date">{note.dayDate}</span>
      {/if}
    {/if}
    {#if canEdit && onDelete}
      <IconButton
        label={m.trip_note_delete()}
        data-testid="trip-note-delete"
        onclick={() => (deleting = true)}
      >
        <Trash2Icon />
      </IconButton>
      <ConfirmDialog
        bind:open={deleting}
        title={m.trip_note_delete()}
        description={m.trip_note_delete_info({ title: name })}
        confirmLabel={m.trip_note_delete_confirm()}
        destructive
        onConfirm={onDelete}
      />
    {/if}
  </header>
  {#if day && day.legs.length > 0}
    <p class="note-route" data-testid="trip-note-route">
      {#each day.legs as leg (leg.toOrdinal)}
        <span class="note-leg">
          <span>{circled(leg.fromOrdinal)}→{circled(leg.toOrdinal)}</span>
          {#if leg.mode === 'drive'}
            <CarIcon class="size-3.5 shrink-0" aria-hidden="true" />
          {:else if leg.mode === 'walk'}
            <FootprintsIcon class="size-3.5 shrink-0" aria-hidden="true" />
          {:else if leg.mode === 'transit'}
            <TrainFrontIcon class="size-3.5 shrink-0" aria-hidden="true" />
          {:else if leg.mode === 'flight'}
            <PlaneIcon class="size-3.5 shrink-0" aria-hidden="true" />
          {:else if leg.mode === 'ferry'}
            <ShipIcon class="size-3.5 shrink-0" aria-hidden="true" />
          {:else}
            <span aria-hidden="true">·</span>
          {/if}
          <span>{km(leg.distanceKm)} · {duration(leg.minutes)}</span>
        </span>
      {/each}
      <span class="note-leg note-sum">Σ {km(day.distanceKm)} · {duration(day.minutes)}</span>
    </p>
  {/if}
  {#if body}
    {@render body()}
  {:else}
    <div class="note-body" data-testid="trip-note-body">
      <BodyView doc={note.body} />
    </div>
  {/if}
</article>

<style>
  .note-pane {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 0.75rem;
    align-content: start;
    min-width: 0;
    max-width: 52rem;
    margin-inline: auto;
    padding: 1rem;
  }
  .note-pane > :global(*) {
    min-width: 0;
  }
  .note-head {
    display: flex;
    flex-wrap: wrap;
    gap: 0.5rem;
    align-items: center;
  }
  .note-title,
  .note-title-input {
    flex: 1 1 8rem;
    min-width: 0;
    min-height: 2.75rem;
    font-size: var(--text-xl);
    font-weight: 600;
  }
  .note-title-input {
    padding: 0 0.25rem;
    border-radius: var(--radius-md);
    background: transparent;
  }
  .note-title-input:hover {
    background: var(--muted);
  }
  .note-title-input:focus-visible,
  .note-date:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: 1px;
  }
  .note-date {
    min-height: 2.75rem;
    padding: 0 0.5rem;
    border: 1px solid var(--border);
    border-radius: var(--radius-md);
    color: var(--muted-foreground);
    font-size: var(--text-base);
    font-variant-numeric: tabular-nums;
  }
  @media (pointer: fine) and (min-width: 48rem) {
    .note-date {
      font-size: var(--text-sm);
    }
  }
  .note-route {
    display: flex;
    flex-wrap: wrap;
    gap: 0.25rem 0.75rem;
    color: var(--muted-foreground);
    font-size: var(--text-sm);
    font-variant-numeric: tabular-nums;
  }
  .note-leg {
    display: inline-flex;
    gap: 0.25rem;
    align-items: center;
  }
  .note-sum {
    color: var(--foreground);
    font-weight: 500;
  }
</style>
