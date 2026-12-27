<!--
  A talk over the whole page: the slide shown, the speaker's notes beside it
  when asked for, and the bar. The page behind is out of reach meanwhile, and
  Tab goes round what is here.

  → PageDown and Space go on, ← PageUp and Shift+Space back, Home and End to
  either end; ↑ and ↓ scroll a slide longer than its room. N shows the notes,
  G all slides, T starts and pauses the timer, Escape closes what is open and
  then the talk. The keys are read from the window, for a slide that nothing
  in is focused, and left alone where they are somebody else's: a field, a
  button's own Space, a dialog or a menu that opened over the slides.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { inField, isLetterKey } from '$lib/keys.ts';
  import type { BodyNode } from '$lib/logic/body-nodes.ts';

  import { coverPage, FullScreen } from './full-screen.svelte.ts';
  import type { SlideDrawing } from './slide-drawing.ts';
  import SlideControls from './SlideControls.svelte';
  import SlideGrid from './SlideGrid.svelte';
  import SlideStage from './SlideStage.svelte';
  import SpeakerNotes from './SpeakerNotes.svelte';
  import { Talk, TalkTimer } from './talk.svelte.ts';

  interface Props {
    /** The page's title; empty for a page without one. */
    title: string;
    /** The page's body as the talk begins: what is written meanwhile changes no slide. */
    body: BodyNode | null;
    drawing: SlideDrawing;
    onEnd: () => void;
  }

  let { title, body, drawing, onEnd }: Props = $props();

  // svelte-ignore state_referenced_locally (made anew for each talk)
  const talk = new Talk(title, body);
  const timer = new TalkTimer();
  const screen = new FullScreen(back);
  $effect(timer.run);

  let show: HTMLElement | undefined;

  /** What opened over the slides; what the slides cover is inert. */
  const OVERLAYS = '[role="dialog"], [role="alertdialog"], [role="menu"], [role="listbox"]';
  /** What Tab stops at. What a closed toggle hides is not drawn. */
  const STOPS =
    'a[href], summary, :is(button, input, select, textarea):enabled, [tabindex]:not([tabindex="-1"])';
  const HIDDEN = '[inert], details:not([open]) > :not(summary)';

  /** Escape: out of all slides first, then out of the talk. */
  function back(): void {
    if (talk.gridOpen) talk.gridOpen = false;
    else onEnd();
  }

  function presented(element: HTMLElement): () => void {
    show = element;
    const uncover = coverPage(element);
    element.focus({ preventScroll: true });
    screen.enter();
    return () => {
      screen.end();
      uncover();
    };
  }

  /** The focus goes round what can take it in the talk, or in all slides while they are open. */
  function moveFocus(from: Element, by: 1 | -1): void {
    const stops = [...(show?.querySelectorAll<HTMLElement>(STOPS) ?? [])].filter(
      (stop) => !stop.closest(HIDDEN),
    );
    const next = stops.findIndex((stop) => stop === from) + by;
    stops.at(next < 0 ? -1 : next % stops.length)?.focus();
  }

  /** The keys that turn the slides. Whether `key` is one. */
  function turned(key: string, shift: boolean): boolean {
    if (key === ' ') talk.turn(shift ? -1 : 1);
    else if (key === 'ArrowRight' || key === 'PageDown') talk.turn(1);
    else if (key === 'ArrowLeft' || key === 'PageUp') talk.turn(-1);
    else if (key === 'Home') talk.go(0);
    else if (key === 'End') talk.go(talk.count - 1);
    else return false;
    return true;
  }

  /** What a key does here. Whether it does anything. */
  function pressed(event: KeyboardEvent, target: Element): boolean {
    const { key } = event;
    if (key === 'Tab') moveFocus(target, event.shiftKey ? -1 : 1);
    else if (key === 'Escape') back();
    else if (!event.repeat && isLetterKey(event, 'g')) talk.gridOpen = !talk.gridOpen;
    else if (talk.gridOpen) return false;
    else if (!event.repeat && isLetterKey(event, 'n')) talk.notesOpen = !talk.notesOpen;
    else if (!event.repeat && isLetterKey(event, 't')) timer.toggle();
    else if (key === 'ArrowDown' || key === 'ArrowUp') {
      const slide = show?.querySelector('[data-testid="wiki-slide"]');
      slide?.scrollBy({ top: key === 'ArrowDown' ? 80 : -80 });
    } else if (key === ' ' && target.closest('button, summary, a')) return false;
    else return turned(key, event.shiftKey);
    return true;
  }

  function onkeydown(event: KeyboardEvent): void {
    const { target } = event;
    if (event.altKey || event.ctrlKey || event.metaKey) return;
    if (!show || !(target instanceof Element)) return;
    // The boxes of a checklist change nothing here, and are no field.
    const field = inField(target) && !target.matches('[type="checkbox"]');
    if (field && event.key !== 'Tab' && event.key !== 'Escape') return;
    if (target !== document.body && !show.contains(target)) return;
    const over = [...document.querySelectorAll(OVERLAYS)].some(
      (each) => !show?.contains(each) && !each.closest('[inert]'),
    );
    if (over || !pressed(event, target)) return;
    event.preventDefault();
    event.stopImmediatePropagation();
  }

  const label = $derived(m.wiki_slides_number({ number: talk.at + 1, count: talk.count }));
</script>

<svelte:window onkeydowncapture={onkeydown} />
<svelte:document onfullscreenchange={screen.changed} />

<div
  class="show"
  role="dialog"
  aria-modal="true"
  aria-label={m.wiki_slides_label({ title: title || m.wiki_page_untitled() })}
  tabindex="-1"
  data-testid="wiki-slides"
  {@attach presented}
>
  <div class="talk" inert={talk.gridOpen}>
    <div class="view">
      {#if talk.slide}
        <SlideStage slide={talk.slide} {label} {drawing} onTurn={talk.turn} />
        {#if talk.notesOpen}<SpeakerNotes notes={talk.slide.notes} {drawing} />{/if}
      {/if}
    </div>
    <SlideControls {talk} {timer} {screen} {onEnd} />
  </div>
  {#if talk.gridOpen}
    <SlideGrid
      slides={talk.deck.slides}
      at={talk.at}
      onChoose={(at: number) => {
        talk.go(at);
        talk.gridOpen = false;
      }}
      onClose={() => {
        talk.gridOpen = false;
      }}
    />
  {/if}
</div>

<style>
  .show {
    position: fixed;
    inset: 0;
    z-index: 50;
    height: 100dvh;
    background: var(--background);
    color: var(--foreground);
    outline: none;
    padding: var(--safe-top) var(--safe-right) 0 var(--safe-left);
  }
  .talk {
    display: flex;
    height: 100%;
    flex-direction: column;
  }
  .view {
    display: flex;
    min-height: 0;
    flex: 1 1 0;
  }
  @media (width < 48rem) {
    .view {
      flex-direction: column;
    }
  }
  @media (width >= 48rem) and (height >= 30rem) {
    .view {
      gap: 1rem;
      padding: 1rem 1rem 0.5rem;
    }
  }
</style>
