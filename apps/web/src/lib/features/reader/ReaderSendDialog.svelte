<!--
  Sends an article on: a new page of a wiki or a new entry of a journal, made of its
  highlights (its summary where none is picked), with its source and the notes if wanted.
  Only where the reader may write is offered, never a diary (`sendTargets`). Once it is
  made, the way to it takes the place of the form. The sending is the store's (`ReaderSends`):
  the dialog may be closed over it, and opened again shows the same one.
-->
<script lang="ts">
  import { onDestroy, onMount, tick, untrack } from 'svelte';

  import { focusAdrift, focusRevealed } from '$lib/focus.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { cutText } from '$lib/logic/canvas-items.ts';
  import { oneLine } from '$lib/logic/reader-digest.ts';
  import type { Container } from '$lib/logic/wire.ts';
  import { problemLine } from '$lib/state/problem-line.ts';
  import type { ReaderHighlight, ReaderItem } from '$lib/state/reader-types.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Checkbox } from '$lib/ui/checkbox/index.js';
  import { Input } from '$lib/ui/input/index.js';

  import ReaderDialog from './ReaderDialog.svelte';
  import { stillIn, type SentPlace } from './reader-place.ts';
  import { answerLost } from './reader-problem.ts';
  import {
    articleDoc,
    enter,
    fits,
    SEND_KINDS,
    sendArticle,
    sendTargets,
    TITLE_MAX,
    type SendKind,
    type SendTarget,
  } from './reader-send.ts';
  import type { ReaderStore } from './reader-store.svelte.ts';

  interface Props {
    open: boolean;
    workspace: Workspace;
    store: ReaderStore;
    item: ReaderItem;
    /** The highlights shown as this was opened, in the order of the text. */
    highlights: readonly ReaderHighlight[];
    onNavigate: (to: SentPlace) => void;
  }

  let { open = $bindable(), workspace, store, item, highlights, onNavigate }: Props = $props();

  const uid = $props.id();
  const kinds: Record<SendKind, { name: () => string; none: () => string; go: () => string }> = {
    page: { name: m.reader_send_page, none: m.reader_send_no_wiki, go: m.reader_send_go_page },
    journal_entry: {
      name: m.reader_send_entry,
      none: m.reader_send_no_journal,
      go: m.reader_send_go_entry,
    },
  };

  /** Starts as what was sent of the article, while what came of that is still to be read. */
  let kind = $state<SendKind>(untrack(() => store.sends.of(item.id)?.kind ?? 'page'));
  /** The title as it was written here; until then it is the article's. */
  let typed = $state<string>();
  let leftOut = $state.raw<readonly string[]>([]);
  let source = $state(true);
  let notes = $state(true);
  let places = $state.raw<Record<SendKind, SendTarget[]>>();
  let chosen = $state<string>();
  /** Whether it is sent from the form shown here, and not from one opened before. */
  let begun = $state(false);
  let problem = $state('');
  let onward = $state<HTMLElement | null>(null);
  let gone = false;

  const offered = $derived(places?.[kind] ?? []);
  const target = $derived(offered.find(({ id }) => id === chosen) ?? offered[0]);
  const picked = $derived(highlights.filter(({ id }) => !leftOut.includes(id)));
  const named = $derived(oneLine(item.title));
  const title = $derived(cutText(typed ?? named, TITLE_MAX[kind]));
  const body = $derived(articleDoc(item, picked, { source, notes }));
  const tooLong = $derived(!fits(body));

  const send = $derived(store.sends.of(item.id));
  const sending = $derived(send?.state === 'going');
  const sent = $derived(send?.state === 'made' ? send : undefined);
  const said = $derived(problem || (send?.state === 'refused' ? send.problem : ''));
  const dirty = $derived(
    !sent && ((typed ?? named) !== named || leftOut.length > 0 || !source || !notes),
  );

  const nameOf = (container: Container): string =>
    container.title.trim() ||
    (container.kind === 'wiki' ? m.wiki_untitled() : m.journal_untitled());

  async function askPlaces(): Promise<void> {
    problem = '';
    try {
      const [page, journal_entry] = await Promise.all([
        sendTargets(workspace, store.workspaceId, 'page'),
        sendTargets(workspace, store.workspaceId, 'journal_entry'),
      ]);
      places = { page, journal_entry };
      // Not chosen by the reader: what came of an earlier sending is still to be read.
      if (page.length === 0 && journal_entry.length > 0) kind = 'journal_entry';
    } catch (error) {
      if (!workspace.ends(error)) problem = problemLine(error, m.reader_send_places_failed);
    }
  }

  function choose(next: SendKind): void {
    kind = next;
    // What was refused was the other one.
    store.sends.forget(item.id);
  }

  async function submit(): Promise<void> {
    if (sending || !target || tooLong || title.trim() === '') return;
    const [as, to, into] = [kind, target, nameOf(target)];
    const draft = { title: title.trim(), body };
    // The reader may be in another workspace by the time an answer comes, with another store.
    const [from, sender] = [store, workspace.me?.id];
    begun = true;
    let asked = false;
    const came = await from.sends.run(
      item.id,
      { kind: as, into },
      async () => {
        await enter(workspace, from.workspaceId, to);
        asked = true;
        return sendArticle(workspace, from.workspaceId, as, to.id, draft);
      },
      (error) => {
        if (from.left) {
          // Said as any write refused, and only to who sent it: another may be signed in by now.
          const theirs = workspace.me?.id === sender && stillIn(workspace, from.workspaceId);
          if (theirs) workspace.report('save', error);
          return undefined;
        }
        if (workspace.ends(error)) return undefined;
        // Lost on the way in, nothing was made yet.
        return asked && answerLost(error)
          ? m.reader_send_unsure({ title: into })
          : problemLine(error, m.reader_send_failed);
      },
    );
    if (!came) return;
    // Closed meanwhile, what came of it is said over the article.
    if (gone || !open) {
      from.say(came.state === 'refused' ? came.problem : m.reader_send_done({ title: into }));
      return;
    }
    // The button pressed is gone with the form: the way on takes the focus it had.
    await tick();
    if (focusAdrift(onward)) focusRevealed(onward);
  }

  async function go(place: SentPlace): Promise<void> {
    open = false;
    await tick();
    onNavigate(place);
  }

  onMount(() => {
    if (open) void askPlaces();
  });
  onDestroy(() => {
    gone = true;
  });
</script>

{#snippet option(label: string, checked: boolean, onChange: (checked: boolean) => void)}
  <label class="flex min-h-8 items-center gap-3 text-sm roomy:min-h-touch">
    <Checkbox {checked} disabled={sending} onCheckedChange={onChange} />
    {label}
  </label>
{/snippet}

{#snippet where()}
  <div class="flex items-center gap-1.5" role="group" aria-label={m.reader_send_as()}>
    {#each SEND_KINDS as one (one)}
      <button
        type="button"
        aria-pressed={kind === one}
        disabled={sending}
        data-testid="reader-send-kind-{one}"
        class={[
          'min-h-8 rounded-md border px-3 text-xs font-medium transition-colors roomy:min-h-touch',
          kind === one
            ? 'border-foreground bg-foreground text-background'
            : 'border-border bg-background text-muted-foreground hover:bg-muted',
        ]}
        onclick={() => {
          choose(one);
        }}
      >
        {kinds[one].name()}
      </button>
    {/each}
  </div>
  {#if target}
    <label class="grid min-w-0 gap-1 text-sm" for="{uid}-into">{m.reader_send_into()}</label>
    <select
      id="{uid}-into"
      class="min-h-touch w-full min-w-0 rounded-lg border border-input-border bg-transparent px-2.5 text-base fine:md:text-sm"
      value={target.id}
      disabled={sending}
      data-testid="reader-send-into"
      onchange={(event) => {
        chosen = event.currentTarget.value;
      }}
    >
      {#each offered as one (one.id)}
        <option value={one.id}>{nameOf(one)}</option>
      {/each}
    </select>
    {#if target.joins}
      <p class="text-xs text-muted-foreground" role="status" data-testid="reader-send-joins">
        {m.reader_send_joins()}
      </p>
    {/if}
  {:else}
    <p class="text-sm text-muted-foreground" data-testid="reader-send-none">
      {kinds[kind].none()}
    </p>
  {/if}
{/snippet}

{#snippet form()}
  {@render where()}
  <label class="grid gap-1 text-sm">
    {m.reader_send_name()}
    <Input
      bind:value={
        () => title,
        (value: string) => {
          typed = value;
        }
      }
      maxlength={TITLE_MAX[kind]}
      disabled={sending}
      data-testid="reader-send-title"
    />
  </label>
  <div class="flex flex-wrap items-center gap-3">
    {@render option(m.reader_send_source(), source, (checked) => (source = checked))}
    {@render option(m.reader_send_notes(), notes, (checked) => (notes = checked))}
  </div>
  {#if highlights.length > 0}
    <ul
      class="flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto overscroll-contain pr-0.5"
      aria-label={m.reader_send_passages()}
      data-testid="reader-send-passages"
    >
      {#each highlights as { id, quoteText, note } (id)}
        <li>
          <label class="flex items-start gap-2 rounded-lg border p-2.5 text-sm">
            <Checkbox
              checked={!leftOut.includes(id)}
              disabled={sending}
              class="mt-1"
              onCheckedChange={(checked: boolean) => {
                leftOut = checked ? leftOut.filter((one) => one !== id) : [...leftOut, id];
              }}
            />
            <span class="min-w-0 flex-1">
              <span class="line-clamp-2">{quoteText}</span>
              {#if note && notes}<span class="line-clamp-2 text-muted-foreground">{note}</span>{/if}
            </span>
          </label>
        </li>
      {/each}
    </ul>
  {/if}
  {#if picked.length === 0}
    <p class="text-xs text-muted-foreground" data-testid="reader-send-summary">
      {item.excerpt.trim() ? m.reader_send_summary() : m.reader_send_no_summary()}
    </p>
  {/if}
  {#if tooLong}
    <p class="text-sm text-destructive" role="alert" data-testid="reader-send-too-long">
      {m.reader_send_too_long()}
    </p>
  {/if}
{/snippet}

<ReaderDialog
  bind:open
  testId="reader-send-dialog"
  title={m.reader_send_open()}
  description={m.reader_send_hint()}
  holds={() => !sending && dirty}
>
  {#if sent}
    <p class="py-4 text-sm" role="status" data-testid="reader-send-done">
      {m.reader_send_done({ title: sent.into })}
    </p>
  {:else if send && sending && !begun}
    <p class="py-4 text-sm" role="status" aria-busy="true" data-testid="reader-send-going">
      {m.reader_send_going({ title: send.into })}
    </p>
  {:else if places}
    {@render form()}
  {:else if !problem}
    <p class="py-4 text-sm text-muted-foreground" role="status" aria-busy="true">
      {m.reader_send_asking()}
    </p>
  {/if}
  {#if said}
    <p class="text-sm text-destructive" role="alert" data-testid="reader-send-problem">{said}</p>
  {/if}
  {#snippet footer()}
    <Button
      variant="outline"
      size="sm"
      class="roomy:min-h-touch"
      onclick={() => {
        open = false;
      }}
    >
      {#if sending}{m.reader_send_leave()}{:else}{sent ? m.ui_close() : m.shared_cancel()}{/if}
    </Button>
    {#if sent}
      {@const { kind: made, place } = sent}
      <Button
        size="sm"
        class="roomy:min-h-touch"
        data-testid="reader-send-go"
        bind:ref={onward}
        onclick={() => void go(place)}
      >
        {kinds[made].go()}
      </Button>
    {:else if places && (begun || !sending)}
      <Button
        size="sm"
        class="roomy:min-h-touch"
        disabled={sending || !target || tooLong || title.trim() === ''}
        aria-busy={sending ? true : undefined}
        data-testid="reader-send-submit"
        onclick={() => void submit()}
      >
        {sending ? m.reader_send_working() : m.reader_send_submit()}
      </Button>
    {:else if problem}
      <Button size="sm" class="roomy:min-h-touch" onclick={() => void askPlaces()}>
        {m.app_retry()}
      </Button>
    {/if}
  {/snippet}
</ReaderDialog>
