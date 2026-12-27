<!--
  A card in the list of the reader's work: done or not, its title (a link to it on its board),
  its board, status, day and people, and the button that makes it the reader's. A phone has
  them on two or three lines, a wide page in columns. Who may not edit the board sees the same without
  what changes it.
-->
<script lang="ts">
  import CalendarClockIcon from '@lucide/svelte/icons/calendar-clock';
  import TriangleAlertIcon from '@lucide/svelte/icons/triangle-alert';
  import UserCheckIcon from '@lucide/svelte/icons/user-check';
  import UserMinusIcon from '@lucide/svelte/icons/user-minus';
  import UserPlusIcon from '@lucide/svelte/icons/user-plus';

  import Avatar from '$lib/components/avatar/Avatar.svelte';
  import { avatarInitial } from '$lib/components/avatar/avatar.ts';
  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import ActionMenu from '$lib/components/menu/ActionMenu.svelte';
  import { followedHere, type MenuAction } from '$lib/components/menu/actions.ts';
  import OptionChip from '$lib/components/option-chip/OptionChip.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { DisplayContext } from '$lib/logic/format.ts';
  import { claimOf, DUE_PRESETS, type WorkClaim } from '$lib/logic/my-work-actions.ts';
  import { dueWindow, type WorkItem, type WorkReader } from '$lib/logic/my-work.ts';
  import { rescheduleDay } from '$lib/logic/today-reschedule.ts';
  import { cardIcon } from '$lib/logic/wire.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Checkbox } from '$lib/ui/checkbox/index.js';

  import type { WorkActions } from './my-work-actions-of.ts';
  import { boardTitle, cardTitle, claimLabel, dayName } from './my-work-texts.ts';

  interface Props {
    item: WorkItem;
    reader: WorkReader;
    context: DisplayContext;
    saving: boolean;
    actions: WorkActions;
  }

  let { item, reader, context, saving, actions }: Props = $props();

  const CLAIM_ICONS: Record<WorkClaim, typeof UserPlusIcon> = {
    claim: UserPlusIcon,
    take: UserCheckIcon,
    unassign: UserMinusIcon,
  };
  const PRESET_NAMES = {
    today: m.today_move_today,
    tomorrow: m.today_move_tomorrow,
    inAWeek: m.my_work_next_week,
  };

  let choosing = $state(false);
  // Unavailable rather than disabled while a change is on its way (the store takes no other):
  // a button disabled under the focus drops it to the page, and the place in the list with it.
  const waiting = $derived(saving ? 'true' : undefined);
  const { card, on, done, dueDay, assignees, status } = $derived(item);
  const title = $derived(cardTitle(card.title));
  const board = $derived(boardTitle(on.board.title));
  const icon = $derived(cardIcon(card));
  const late = $derived(dueWindow(item, reader) === 'overdue');
  const day = $derived(dueDay && dayName(dueDay, reader.today, context));
  const people = $derived(assignees.map((id) => ({ id, name: actions.nameOf(id) })));
  const claim = $derived(on.canEdit ? claimOf(item, reader.me) : undefined);
  // Once the menu has closed: a change may take the row away, and with it where the focus goes back.
  const days = $derived<MenuAction[]>([
    ...DUE_PRESETS.map((preset) => ({
      id: preset,
      label: PRESET_NAMES[preset](),
      hint: dayHint(preset),
      afterClose: () => {
        actions.reschedule(item, preset);
      },
    })),
    {
      id: 'clear',
      label: m.my_work_due_clear(),
      separated: true,
      disabled: dueDay === undefined,
      afterClose: () => {
        actions.reschedule(item, undefined);
      },
    },
  ]);

  const dayHint = (preset: (typeof DUE_PRESETS)[number]): string =>
    actions.dateOf(rescheduleDay(preset, reader.today));
</script>

{#snippet due()}
  {#if late}
    <TriangleAlertIcon class="size-4 shrink-0" aria-hidden="true" />
    <span class="sr-only">{m.my_work_overdue()}</span>
  {:else}
    <CalendarClockIcon class="size-4 shrink-0" aria-hidden="true" />
  {/if}
  <span class="truncate">{day ?? m.my_work_due_none()}</span>
{/snippet}

<div class="row" class:done aria-busy={saving} data-testid="my-work-row" data-card={card.id}>
  <div class="tick">
    {#if on.rule}
      <Checkbox
        bind:checked={
          () => done,
          () => {
            actions.toggle(item);
          }
        }
        disabled={!on.canEdit}
        aria-disabled={waiting}
        class="aria-disabled:opacity-50"
        aria-label={m.my_work_done({ title })}
        data-testid="my-work-done"
      />
    {/if}
  </div>
  <a
    class="title"
    href={actions.href(item)}
    data-testid="my-work-title"
    onclick={(event) => {
      if (!followedHere(event)) return;
      event.preventDefault();
      actions.open(item);
    }}
  >
    {#if icon}<span aria-hidden="true">{icon}</span>{/if}
    {title}
  </a>
  <div class="facts">
    <span class="board" data-testid="my-work-board">
      <span class="badge" aria-hidden="true">
        {on.board.icon || avatarInitial(board, context.locale)}
      </span>
      <span class="truncate">{board}</span>
    </span>
    <span class="status">
      {#if status}<OptionChip name={status.label} color={status.color} />{/if}
    </span>
    <span class="due" class:late data-testid="my-work-due">
      {#if on.canEdit && on.due}
        <ActionMenu
          bind:open={
            () => choosing,
            (open: boolean) => {
              choosing = open && !saving;
            }
          }
          title={m.my_work_due_menu({ title })}
          actions={days}
          align="start"
        >
          {#snippet trigger(props: Record<string, unknown>)}
            <Button
              {...props}
              variant="ghost"
              size="sm"
              class="aria-disabled:opacity-50 roomy:min-h-touch"
              aria-disabled={waiting}
              data-testid="my-work-reschedule"
            >
              <span class="sr-only">{m.my_work_due_menu({ title })}:</span>
              {@render due()}
            </Button>
          {/snippet}
        </ActionMenu>
      {:else if dueDay}
        <span class="fixed-day">{@render due()}</span>
      {/if}
    </span>
    <span class="people" data-testid="my-work-people">
      {#each people.slice(0, 3) as person (person.id)}
        <Avatar
          name={person.name}
          colorKey={person.id}
          locale={context.locale}
          decorative={people.length === 1}
        />
      {/each}
      {#if people.length > 3}<span>+{people.length - 3}</span>{/if}
      {#if people.length === 1}<span class="name truncate">{people[0]?.name}</span>{/if}
    </span>
  </div>
  <div class="claim">
    {#if claim}
      {@const Icon = CLAIM_ICONS[claim]}
      <IconButton
        variant="quiet"
        label={claimLabel(claim, on.people[0]?.name ?? '', people[0]?.name ?? '')}
        aria-disabled={waiting}
        class="aria-disabled:opacity-50"
        data-testid="my-work-claim"
        data-claim={claim}
        onclick={() => {
          actions.claim(item);
        }}
      >
        <Icon aria-hidden="true" />
      </IconButton>
    {/if}
  </div>
</div>

<style>
  .row {
    display: grid;
    grid-template-columns: 1.25rem minmax(0, 1fr) auto;
    grid-template-areas: 'tick title claim' 'tick facts claim';
    align-items: center;
    column-gap: 0.625rem;
    padding: 0.5rem 0.75rem;
    border-bottom: 1px solid var(--border);
    font-size: 0.875rem;
  }

  .row:hover {
    background: color-mix(in oklab, var(--muted) 50%, transparent);
  }

  .tick {
    grid-area: tick;
  }

  .title {
    grid-area: title;
    overflow: hidden;
    padding-block: 0.25rem;
    border-radius: 0.25rem;
    font-weight: 500;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .title:hover {
    text-decoration: underline;
  }

  .title:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: -2px;
  }

  .done .title {
    color: var(--muted-foreground);
    text-decoration: line-through;
  }

  .claim {
    grid-area: claim;
    min-width: 2rem;
  }

  /* Where there is no room for all, the day and the people go to a line of their own. */
  .facts {
    display: flex;
    flex-flow: row wrap;
    grid-area: facts;
    align-items: center;
    column-gap: 0.5rem;
    min-width: 0;
    min-height: 2rem;
    color: var(--muted-foreground);
  }

  .facts > span {
    display: flex;
    align-items: center;
    gap: 0.375rem;
    min-width: 0;
    max-width: 100%;
  }

  /* The day itself, not the edge of its button, is under what is above it. */
  .facts > .due {
    margin-inline-start: -0.6875rem;
  }

  /* As far in as the button is of those that can be changed. */
  .fixed-day {
    display: flex;
    align-items: center;
    gap: 0.375rem;
    padding-inline: 0.6875rem;
  }

  .facts > span:empty {
    display: none;
  }

  .badge {
    display: inline-grid;
    flex: none;
    place-items: center;
    width: 1.25rem;
    height: 1.25rem;
    border-radius: 0.25rem;
    background: var(--muted);
    font-size: 0.75rem;
  }

  /* A phone has the picture alone; the name is there for who cannot see it. */
  .name {
    position: absolute;
    clip-path: inset(50%);
    width: 1px;
    height: 1px;
  }

  .late,
  .late :global(button) {
    color: var(--destructive);
    font-weight: 500;
  }

  /* One line in columns once the list is wide: every row's facts under the last one's. */
  @container work (min-width: 60rem) {
    .row {
      grid-template-columns: 1.25rem minmax(0, 1fr) 40rem 2.75rem;
      grid-template-areas: 'tick title facts claim';
    }

    .facts {
      display: grid;
      grid-template-columns: 12rem 8.5rem 9.5rem minmax(0, 1fr);
    }

    .facts > span:empty {
      display: flex;
    }

    .facts > .due {
      margin-inline-start: 0;
    }

    .name {
      position: static;
      clip-path: none;
      width: auto;
      height: auto;
    }
  }
</style>
