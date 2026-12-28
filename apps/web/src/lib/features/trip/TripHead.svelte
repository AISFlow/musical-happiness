<!--
  The head of a trip: its title and sums, its offline files (the workbook, GPX,
  GeoJSON and a calendar, the workbook's template; of a trip read by its link,
  the calendar alone) and, for an editor, a workbook written over the trip and
  the trip's settings; the tabs that choose
  the pane on a phone; and what went wrong, or what a workbook gave.
-->
<script lang="ts">
  import CalendarIcon from '@lucide/svelte/icons/calendar';
  import DownloadIcon from '@lucide/svelte/icons/download';
  import SettingsIcon from '@lucide/svelte/icons/settings';
  import UploadIcon from '@lucide/svelte/icons/upload';
  import XIcon from '@lucide/svelte/icons/x';
  import { tick, type Snippet } from 'svelte';

  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import ActionMenu from '$lib/components/menu/ActionMenu.svelte';
  import type { MenuAction } from '$lib/components/menu/actions.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { paneCovered } from '$lib/layout/over-pane.svelte.ts';
  import { fileName, saveBlob } from '$lib/save.ts';
  import type { TripExportFormat } from '$lib/state/trip-types.ts';
  import type { TripStore } from '$lib/state/trip.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';

  import type { TripShown, TripTabName } from './trip-format.ts';
  import TripSettingsDrawer from './TripSettingsDrawer.svelte';

  interface Props {
    /** The trip, its open note as it is being written. */
    trip: TripShown;
    edit?: TripStore | undefined;
    own: boolean;
    /** The way of all the days, in kilometers. */
    totalKm: number;
    hasLivePlaces?: boolean;
    tab: TripTabName;
    onTab: (tab: TripTabName) => void;
    tools?: Snippet | undefined;
    notice?: Snippet | undefined;
    onReplace?: ((file: File) => void) | undefined;
  }

  let {
    trip,
    edit,
    own,
    totalKm,
    hasLivePlaces = false,
    tab,
    onTab,
    tools,
    notice,
    onReplace,
  }: Props = $props();

  let settingsOpen = $state(false);
  let settingsKey = $state(0);
  let settingsButton = $state<HTMLElement | null>(null);
  let exportButton = $state<HTMLElement | null>(null);
  let menuOpen = $state(false);
  let workbook = $state<HTMLInputElement | null>(null);
  let downloadingTemplate = $state(false);
  let dismissedTripId = $state<string | undefined>(undefined);
  /** Why no calendar was saved. */
  let calendarProblem = $state<(() => string) | undefined>();

  const uid = $props.id();
  const TABS: readonly { id: TripTabName; label: () => string }[] = [
    { id: 'notes', label: m.trip_tab_notes },
    { id: 'map', label: m.trip_tab_map },
    { id: 'money', label: m.trip_tab_money },
  ];

  /** Saves the calendar of the trip as it is on the screen, made here: a link has no other. */
  async function saveCalendar(): Promise<void> {
    calendarProblem = undefined;
    try {
      const { tripCalendar } = await import('./trip-calendar.ts');
      const calendar = tripCalendar(trip, Date.now());
      if (calendar === undefined) {
        calendarProblem = m.trip_calendar_no_dates;
        return;
      }
      const name = fileName(trip.container.title || m.trip_untitled(), '.ics', 'trip');
      saveBlob(new Blob([calendar], { type: 'text/calendar;charset=utf-8' }), name);
    } catch {
      calendarProblem = m.trip_calendar_failed;
    }
  }

  async function save(format: TripExportFormat | 'template'): Promise<void> {
    if (!edit) return;
    if (format === 'template') {
      if (downloadingTemplate) return;
      downloadingTemplate = true;
    }
    try {
      const api = await edit.api();
      const file =
        format === 'template'
          ? await api.templateXlsx(edit.workspaceId)
          : await api.exportFile(edit.workspaceId, edit.tripId, format);
      saveBlob(file.bytes, file.name);
    } catch (error) {
      edit.problem = error;
    } finally {
      if (format === 'template') downloadingTemplate = false;
    }
  }

  const showWorkbookBar = $derived(
    Boolean(edit?.canEdit && onReplace) &&
      dismissedTripId !== trip.container.id &&
      !edit?.problem &&
      !notice &&
      !hasLivePlaces &&
      trip.extractedPlaces.length === 0 &&
      trip.expenses.length === 0 &&
      trip.travelers.length === 0 &&
      !trip.settings.startDate &&
      !trip.settings.endDate &&
      (trip.settings.budgetHomeMinor === null || trip.settings.budgetHomeMinor === undefined) &&
      trip.notes.length <= 3 &&
      trip.daySummaries.every((d) => d.placeCount === 0 && d.distanceKm === 0),
  );

  const actions = $derived<MenuAction[]>([
    ...(['xlsx', 'gpx', 'geojson', 'ics'] as const).map((format) => ({
      id: format,
      label: m.trip_export_as({ format: `.${format}` }),
      run: () => void (format === 'ics' ? saveCalendar() : save(format)),
    })),
    {
      id: 'template',
      label: m.trip_template_xlsx(),
      separated: true,
      run: () => void save('template'),
    },
    ...(onReplace
      ? [
          {
            id: 'replace',
            label: m.trip_replace_xlsx(),
            run: () => {
              workbook?.click();
            },
          },
        ]
      : []),
  ]);

  /** Arrow keys move between the tabs, as a tab list does. */
  function onTabKey(event: KeyboardEvent): void {
    const at = TABS.findIndex((one) => one.id === tab);
    const step = event.key === 'ArrowRight' ? 1 : event.key === 'ArrowLeft' ? -1 : 0;
    if (step === 0) return;
    event.preventDefault();
    const next = TABS[(at + step + TABS.length) % TABS.length];
    if (!next) return;
    onTab(next.id);
    document.getElementById(`${uid}-tab-${next.id}`)?.focus();
  }
</script>

<header class="trip-head" inert={paneCovered() || undefined}>
  <div class="trip-bar">
    <h1 class="trip-title" data-testid="trip-title">
      {#if trip.container.icon}<span aria-hidden="true">{trip.container.icon}</span>{/if}
      {trip.container.title || m.trip_untitled()}
    </h1>
    <span class="trip-sums" data-testid="trip-summary">
      {#if trip.settings.startDate}
        {trip.settings.startDate}{trip.settings.endDate ? ` – ${trip.settings.endDate}` : ''}
      {:else}
        {m.trip_no_dates()}
      {/if}
      · {m.trip_total_km({
        km: totalKm < 10 ? Math.round(totalKm * 10) / 10 : Math.round(totalKm),
      })}
    </span>
    <span class="trip-tools">
      {#if edit}
        <ActionMenu bind:open={menuOpen} title={m.trip_offline_files()} {actions} align="end">
          {#snippet trigger(props: Record<string, unknown>)}
            <Button
              bind:ref={exportButton}
              {...props}
              variant="ghost"
              size="sm"
              class="roomy:min-h-touch roomy:min-w-touch"
              data-testid="trip-export"
            >
              <DownloadIcon />
              <span class="trip-tool-words">{m.trip_offline_files()}</span>
            </Button>
          {/snippet}
        </ActionMenu>
      {:else}
        <IconButton
          label={m.trip_export_as({ format: '.ics' })}
          data-testid="trip-calendar"
          onclick={() => void saveCalendar()}
        >
          <CalendarIcon />
        </IconButton>
      {/if}
      {@render tools?.()}
      {#if edit?.canEdit}
        <IconButton
          bind:ref={settingsButton}
          label={m.trip_settings()}
          data-testid="trip-settings"
          onclick={() => {
            settingsKey += 1;
            settingsOpen = true;
          }}
        >
          <SettingsIcon />
        </IconButton>
      {/if}
    </span>
  </div>
  {#if onReplace}
    <input
      bind:this={workbook}
      type="file"
      accept=".xlsx,application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
      class="trip-file"
      data-testid="trip-replace-xlsx"
      tabindex="-1"
      aria-hidden="true"
      onchange={(event) => {
        const file = event.currentTarget.files?.[0];
        event.currentTarget.value = '';
        if (file) onReplace(file);
      }}
    />
  {/if}
  {#if edit?.problem}
    <p class="trip-problem" role="alert" data-testid="trip-problem">
      {m.trip_change_refused()}
      <button type="button" class="trip-problem-close" onclick={() => (edit.problem = undefined)}>
        {m.ui_close()}
      </button>
    </p>
  {/if}
  <!-- On the page from the start: a live region that appears with its words is often not read. -->
  <p class="trip-notice" role="status" data-testid="trip-calendar-problem">
    {calendarProblem?.() ?? ''}
  </p>
  {#if notice}
    <div class="trip-notice" role="status" data-testid="trip-notice">{@render notice()}</div>
  {/if}
  {#if showWorkbookBar}
    <div class="trip-workbook-bar" data-testid="trip-workbook-bar">
      <span class="trip-workbook-hint">{m.trip_workbook_bar_hint()}</span>
      <div class="trip-workbook-actions">
        <Button
          variant="outline"
          size="sm"
          class="max-w-full aria-disabled:opacity-50 roomy:min-h-touch"
          data-testid="trip-template-xlsx"
          aria-disabled={downloadingTemplate}
          aria-busy={downloadingTemplate}
          onclick={() => {
            if (!downloadingTemplate) void save('template');
          }}
        >
          <DownloadIcon />
          {m.trip_template_xlsx()}
        </Button>
        <Button
          variant="outline"
          size="sm"
          class="max-w-full roomy:min-h-touch"
          data-testid="trip-import-xlsx"
          onclick={() => workbook?.click()}
        >
          <UploadIcon />
          {m.trip_import_xlsx_action()}
        </Button>
        <IconButton
          label={m.ui_close()}
          data-testid="trip-workbook-bar-dismiss"
          onclick={() => {
            dismissedTripId = trip.container.id;
            void tick().then(() => exportButton?.focus());
          }}
        >
          <XIcon />
        </IconButton>
      </div>
    </div>
  {/if}
  <div
    class="trip-tabs"
    role="tablist"
    tabindex="-1"
    aria-label={m.trip_tabs()}
    onkeydown={onTabKey}
  >
    {#each TABS as one (one.id)}
      <button
        type="button"
        role="tab"
        id={`${uid}-tab-${one.id}`}
        aria-selected={tab === one.id}
        tabindex={tab === one.id ? 0 : -1}
        data-testid={`trip-tab-${one.id}`}
        class="trip-tab"
        onclick={() => {
          onTab(one.id);
        }}
      >
        {one.label()}
      </button>
    {/each}
  </div>
</header>

{#if edit && settingsOpen}
  {#key settingsKey}
    <TripSettingsDrawer
      bind:open={settingsOpen}
      {trip}
      {edit}
      {own}
      returnFocus={() => settingsButton}
    />
  {/key}
{/if}

<style>
  .trip-head {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 0.5rem;
    padding: 0.75rem 1rem 0;
    border-bottom: 1px solid var(--border);
    background: var(--background);
  }
  .trip-bar {
    display: flex;
    flex-wrap: wrap;
    gap: 0.25rem 0.75rem;
    align-items: center;
  }
  .trip-title {
    display: flex;
    gap: 0.5rem;
    align-items: center;
    min-width: 0;
    font-size: var(--text-xl);
    font-weight: 600;
    line-height: 1.3;
    overflow-wrap: anywhere;
  }
  .trip-sums {
    color: var(--muted-foreground);
    font-size: var(--text-sm);
    font-variant-numeric: tabular-nums;
  }
  .trip-tools {
    display: flex;
    flex-wrap: wrap;
    gap: 0.25rem;
    align-items: center;
    margin-inline-start: auto;
  }
  /* On a phone the icon alone, so that the tools stay in one line; the words are still its name. */
  @media (max-width: 27rem) {
    .trip-tool-words {
      position: absolute;
      width: 1px;
      height: 1px;
      overflow: hidden;
      clip-path: inset(50%);
      white-space: nowrap;
    }
  }
  .trip-file {
    display: none;
  }
  .trip-tabs {
    display: flex;
    gap: 0.25rem;
  }
  .trip-tab {
    min-height: 2.75rem;
    padding: 0 0.75rem;
    color: var(--muted-foreground);
    border-bottom: 2px solid transparent;
    font-size: var(--text-sm);
    font-weight: 500;
    white-space: nowrap;
  }
  .trip-tab[aria-selected='true'] {
    color: var(--foreground);
    border-bottom-color: var(--primary);
  }
  .trip-problem,
  .trip-notice,
  .trip-workbook-bar {
    display: flex;
    flex-wrap: wrap;
    gap: 0.375rem 0.75rem;
    align-items: center;
    min-width: 0;
    padding: 0.5rem 0.75rem;
    border-radius: var(--radius-md);
    font-size: var(--text-sm);
  }
  .trip-problem {
    background: color-mix(in oklab, var(--destructive) 12%, transparent);
    color: var(--destructive);
  }
  .trip-notice,
  .trip-workbook-bar {
    background: var(--muted);
  }
  .trip-notice:empty {
    display: none;
  }
  .trip-workbook-hint {
    min-width: 0;
    flex: 1 1 16rem;
    color: var(--muted-foreground);
  }
  .trip-workbook-actions {
    display: flex;
    flex-wrap: wrap;
    gap: 0.375rem;
    align-items: center;
    min-width: 0;
  }
  .trip-problem-close {
    margin-inline-start: auto;
    min-height: 2.75rem;
    padding: 0 0.5rem;
    text-decoration: underline;
  }
  .trip-tab:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: -2px;
  }
  @media (min-width: 1024px) {
    .trip-head {
      padding-bottom: 0.75rem;
    }
    .trip-tabs {
      display: none;
    }
  }
</style>
