<!--
  Form for creating or editing a `BoardCardTemplate` inside `CardTemplateDialog`,
  including `{{date}}`/`{{week}}` live title preview, default board properties,
  Markdown body, default toggle, and optional recurring auto-creation schedule.
-->
<script lang="ts">
  import Trash2Icon from '@lucide/svelte/icons/trash-2';

  import { CARD_TEMPLATES } from '$lib/api/contract-bounds.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import {
    COMMON_TEMPLATE_TIMEZONES,
    isValidTemplateRecurrence,
    renderCardTemplateTitle,
  } from '$lib/logic/card-template-pattern.ts';
  import type { PropertyTemplate, PropertyValue } from '$lib/logic/wire.ts';
  import type {
    BoardCardTemplate,
    NewBoardCardTemplate,
    TemplateRecurrence,
    TemplateRecurrenceKind,
  } from '$lib/state/board-card-template-types.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Input } from '$lib/ui/input/index.js';
  import { Switch } from '$lib/ui/switch/index.js';

  import { weekdayLabel } from '$lib/components/card-templates/recurrence-label.ts';

  interface Props {
    /** Existing template when editing, or `undefined` when creating a new one. */
    template: BoardCardTemplate | undefined;
    /** Board card property definitions for editing default property values. */
    cardProperties: readonly PropertyTemplate[];
    /** Reader's regional IANA time zone used as default recurrence timezone. */
    defaultTimeZone: string;
    saving: boolean;
    onSave: (draft: NewBoardCardTemplate, clearRecurrence: boolean) => void;
    onDelete?: () => void;
    onInstantiate?: () => void;
  }

  let {
    template,
    cardProperties,
    defaultTimeZone,
    saving,
    onSave,
    onDelete,
    onInstantiate,
  }: Props = $props();

  let name = $derived(template?.name ?? '');
  let icon = $derived(template?.icon ?? '');
  let titlePattern = $derived(template?.titlePattern ?? '');
  let bodyMarkdown = $derived(template?.bodyMarkdown ?? '');
  let isDefault = $derived(template?.isDefault ?? false);
  let recKind = $derived<'none' | TemplateRecurrenceKind>(template?.recurrence?.kind ?? 'none');
  let recDay = $derived(template?.recurrence?.day ?? 1);
  let recTime = $derived(template?.recurrence?.time ?? '09:00');
  let recTz = $derived(template?.recurrence?.tz ?? (defaultTimeZone || 'Asia/Seoul'));
  let defaultProps = $derived<Record<string, PropertyValue>>(
    template ? structuredClone(template.defaultProperties) : {},
  );

  const editableProperties = $derived(
    cardProperties.filter((prop) => ['select', 'text', 'number', 'checkbox'].includes(prop.type)),
  );

  const timeZones = $derived(
    COMMON_TEMPLATE_TIMEZONES.includes(recTz as (typeof COMMON_TEMPLATE_TIMEZONES)[number])
      ? [...COMMON_TEMPLATE_TIMEZONES]
      : [recTz, ...COMMON_TEMPLATE_TIMEZONES],
  );

  const previewTitle = $derived(
    renderCardTemplateTitle(titlePattern, name, new Date(), recTz || defaultTimeZone),
  );

  const recurrenceDraft = $derived.by<TemplateRecurrence | undefined>(() => {
    if (recKind === 'none') return undefined;
    return {
      kind: recKind,
      ...(recKind === 'daily' ? {} : { day: recDay }),
      time: recTime.trim(),
      tz: recTz.trim(),
    };
  });

  const canSave = $derived(
    !saving &&
      name.trim() !== '' &&
      (recurrenceDraft === undefined || isValidTemplateRecurrence(recurrenceDraft)),
  );

  function setDefaultProp(id: string, value: PropertyValue | undefined): void {
    if (value === undefined || value === '') {
      defaultProps = Object.fromEntries(Object.entries(defaultProps).filter(([key]) => key !== id));
    } else {
      defaultProps = { ...defaultProps, [id]: value };
    }
  }

  function submit(event: SubmitEvent): void {
    event.preventDefault();
    if (!canSave) return;
    onSave(
      {
        name: name.trim(),
        icon: icon.trim(),
        titlePattern,
        defaultProperties: defaultProps,
        bodyMarkdown,
        isDefault,
        ...(recurrenceDraft ? { recurrence: recurrenceDraft } : {}),
      },
      recKind === 'none',
    );
  }

  const selectClass =
    'h-9 w-full min-w-0 rounded-md border border-input-border bg-transparent px-2 text-base text-foreground focus-visible:border-ring focus-visible:ring-2 focus-visible:ring-ring/50 focus-visible:outline-none dark:bg-input/30 fine:md:text-sm';
</script>

<form class="flex flex-col gap-3" onsubmit={submit} data-testid="card-template-form">
  <div class="grid gap-2" style="grid-template-columns: minmax(0, 1fr) 5.5rem">
    <label class="grid gap-1 text-xs">
      <span class="font-medium text-muted-foreground">{m.card_template_name()}</span>
      <Input
        bind:value={name}
        maxlength={CARD_TEMPLATES.nameMaxChars}
        required
        autocomplete="off"
        data-testid="template-name"
        placeholder={m.card_template_name_placeholder()}
      />
    </label>
    <label class="grid gap-1 text-xs">
      <span class="font-medium text-muted-foreground">{m.card_template_icon()}</span>
      <Input
        bind:value={icon}
        maxlength={CARD_TEMPLATES.iconMaxChars}
        autocomplete="off"
        data-testid="template-icon"
        placeholder="📝"
      />
    </label>
  </div>

  <label class="grid gap-1 text-xs">
    <span class="font-medium text-muted-foreground">{m.card_template_title_pattern()}</span>
    <Input
      bind:value={titlePattern}
      maxlength={CARD_TEMPLATES.titlePatternMaxChars}
      autocomplete="off"
      data-testid="template-title-pattern"
      placeholder={m.card_template_title_pattern_placeholder({
        dateToken: '{{date}}',
        weekToken: '{{week}}',
      })}
    />
    {#if previewTitle}
      <span class="text-xs text-muted-foreground" data-testid="template-title-preview">
        {m.card_template_title_preview({ title: previewTitle })}
      </span>
    {/if}
  </label>

  {#if editableProperties.length > 0}
    <fieldset class="grid gap-2 rounded-md border border-border p-2.5 text-xs">
      <legend class="px-1 font-medium text-muted-foreground">
        {m.card_template_default_props()}
      </legend>
      {#each editableProperties as prop (prop.id)}
        {#if prop.type === 'select'}
          <label class="grid gap-1">
            <span class="text-muted-foreground">{prop.name}</span>
            <select
              class={selectClass}
              data-template-prop={prop.id}
              value={typeof defaultProps[prop.id] === 'string'
                ? (defaultProps[prop.id] as string)
                : ''}
              onchange={(e) => {
                setDefaultProp(prop.id, e.currentTarget.value || undefined);
              }}
            >
              <option value="">-</option>
              {#each prop.options as opt (opt.id)}
                <option value={opt.id}>{opt.label}</option>
              {/each}
            </select>
          </label>
        {:else if prop.type === 'checkbox'}
          <label class="flex items-center justify-between gap-2">
            <span class="text-foreground">{prop.name}</span>
            <Switch
              aria-label={prop.name}
              checked={defaultProps[prop.id] === 'true'}
              onCheckedChange={(checked) => {
                setDefaultProp(prop.id, checked ? 'true' : undefined);
              }}
            />
          </label>
        {:else}
          <label class="grid gap-1">
            <span class="text-muted-foreground">{prop.name}</span>
            <Input
              type={prop.type === 'number' ? 'number' : 'text'}
              value={typeof defaultProps[prop.id] === 'string'
                ? (defaultProps[prop.id] as string)
                : ''}
              oninput={(e: Event & { currentTarget: HTMLInputElement }) => {
                setDefaultProp(prop.id, e.currentTarget.value || undefined);
              }}
            />
          </label>
        {/if}
      {/each}
    </fieldset>
  {/if}

  <label class="grid gap-1 text-xs">
    <span class="font-medium text-muted-foreground">{m.card_template_body()}</span>
    <textarea
      bind:value={bodyMarkdown}
      rows={5}
      data-testid="template-body-markdown"
      placeholder={m.card_template_body_placeholder()}
      class="min-h-24 w-full rounded-md border border-input-border bg-transparent p-2 font-mono text-sm text-foreground focus-visible:border-ring focus-visible:ring-2 focus-visible:ring-ring/50 focus-visible:outline-none dark:bg-input/30"
    ></textarea>
  </label>

  <label
    class="flex items-center justify-between gap-2 rounded-md border border-border px-3 py-2 text-xs"
  >
    <span class="font-medium text-foreground" style="word-break: keep-all">
      {m.card_template_default_toggle()}
    </span>
    <Switch
      aria-label={m.card_template_default_toggle()}
      data-testid="template-is-default"
      bind:checked={isDefault}
    />
  </label>

  <fieldset class="grid gap-2 rounded-md border border-border p-2.5 text-xs">
    <legend class="px-1 font-medium text-muted-foreground">{m.card_template_recurrence()}</legend>
    <select
      class={selectClass}
      aria-label={m.card_template_recurrence()}
      data-testid="template-recurrence-kind"
      value={recKind}
      onchange={(e) => {
        recKind = e.currentTarget.value as 'none' | TemplateRecurrenceKind;
        if (recKind === 'weekly' && (recDay < 1 || recDay > 7)) recDay = 1;
        if (recKind === 'monthly' && (recDay < 1 || recDay > 31)) recDay = 1;
      }}
    >
      <option value="none">{m.card_template_recurrence_none()}</option>
      <option value="daily">{m.card_template_recurrence_daily()}</option>
      <option value="weekly">{m.card_template_recurrence_weekly()}</option>
      <option value="monthly">{m.card_template_recurrence_monthly()}</option>
    </select>

    {#if recKind !== 'none'}
      <div class="grid grid-cols-2 gap-2">
        {#if recKind === 'weekly'}
          <label class="grid gap-1">
            <span class="text-muted-foreground">{m.card_template_recurrence_weekday()}</span>
            <select
              class={selectClass}
              data-testid="template-recurrence-day"
              value={String(recDay)}
              onchange={(e) => {
                recDay = Number(e.currentTarget.value);
              }}
            >
              {#each [1, 2, 3, 4, 5, 6, 7] as day (day)}
                <option value={String(day)}>{weekdayLabel(day)}</option>
              {/each}
            </select>
          </label>
        {:else if recKind === 'monthly'}
          <label class="grid gap-1">
            <span class="text-muted-foreground">{m.card_template_recurrence_monthday()}</span>
            <Input
              type="number"
              min={1}
              max={31}
              data-testid="template-recurrence-day"
              value={String(recDay)}
              oninput={(e: Event & { currentTarget: HTMLInputElement }) => {
                const n = Number(e.currentTarget.value);
                if (Number.isInteger(n)) recDay = Math.max(1, Math.min(31, n));
              }}
            />
          </label>
        {/if}

        <label class="grid gap-1">
          <span class="text-muted-foreground">{m.card_template_recurrence_time()}</span>
          <Input type="time" bind:value={recTime} data-testid="template-recurrence-time" />
        </label>
      </div>

      <label class="grid gap-1">
        <span class="text-muted-foreground">{m.card_template_recurrence_tz()}</span>
        <select class={selectClass} data-testid="template-recurrence-tz" bind:value={recTz}>
          {#each timeZones as tz (tz)}
            <option value={tz}>{tz}</option>
          {/each}
        </select>
      </label>
    {/if}
  </fieldset>

  <div class="flex flex-wrap items-center gap-2 pt-1">
    <Button type="submit" disabled={!canSave} data-testid="template-save">
      {m.card_template_save()}
    </Button>
    {#if template && onInstantiate}
      <Button
        type="button"
        variant="secondary"
        disabled={saving}
        data-testid="template-instantiate"
        onclick={onInstantiate}
      >
        {m.card_template_create_card()}
      </Button>
    {/if}
    {#if template && onDelete}
      <Button
        type="button"
        variant="ghost"
        class="ml-auto text-destructive"
        disabled={saving}
        data-testid="template-delete"
        onclick={onDelete}
      >
        <Trash2Icon class="size-4" aria-hidden="true" />
        {m.card_template_delete()}
      </Button>
    {/if}
  </div>
</form>
