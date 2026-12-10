<!--
  Copying a published site into a workspace of the reader's own: the workspaces they
  work in to choose from, or, for a reader who is not signed in, the way to sign in and
  come back here. What the copy leaves behind is said before it is made.
-->
<script lang="ts">
  import { untrack } from 'svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { closeOnBack } from '$lib/layout/back.svelte.ts';
  import type { SiteTarget } from '$lib/state/site-reader.ts';
  import { Button } from '$lib/ui/button/index.js';
  import * as Dialog from '$lib/ui/dialog/index.js';

  import { cloneFailureOf, type CloneFailure, type SiteView } from './site-view.svelte.ts';

  interface Props {
    open: boolean;
    view: SiteView;
    slug: string;
    siteTitle: string;
    /** The address of the copy in its workspace. */
    copyHref: (workspaceId: string, containerId: string) => string;
    /** Sends a reader who is not signed in to sign in, to come back to the site. */
    onsignin: () => void;
  }

  let { open = $bindable(), view, slug, siteTitle, copyHref, onsignin }: Props = $props();

  type Step = 'loading' | 'signedOut' | 'choose' | 'working' | 'done' | 'failed';
  let step = $state<Step>('loading');
  let targets = $state.raw<SiteTarget[]>([]);
  let chosen = $state('');
  let made = $state('');
  /** Why the last copy or read failed. */
  let failure = $state<Exclude<CloneFailure, 'signedOut'>>('other');
  let readings = 0;

  // While a copy is made, "back" leaves the dialog open with its entry, as every way
  // of closing it does: the copy's end is told here.
  closeOnBack(
    () => open,
    () => {
      if (step !== 'working') open = false;
    },
    () => step === 'working',
  );

  // Opened (by the top bar's button, which the dialog's own `onOpenChange` is not told
  // of), it asks anew where a copy may go, unless a copy is still being made: that one
  // is shown to its end. Closed however it closes, a read still on its way is let go.
  $effect(() => {
    if (!open) return;
    if (untrack(() => step) !== 'working') void readTargets();
    return () => {
      readings += 1;
    };
  });

  async function readTargets(): Promise<void> {
    const reading = ++readings;
    step = 'loading';
    try {
      const found = await view.targets();
      if (reading !== readings) return;
      if (found === undefined) {
        step = 'signedOut';
        return;
      }
      targets = found;
      chosen = found.find((one) => one.kind === 'shared')?.id ?? found[0]?.id ?? '';
      step = 'choose';
    } catch {
      if (reading !== readings) return;
      failure = 'other';
      step = 'failed';
    }
  }

  async function copy(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (!chosen || step === 'working') return;
    // `working` is the copy's guard: nothing asks another, nor reads the workspaces
    // anew, before this one has ended and been told.
    step = 'working';
    try {
      const containerId = await view.clone(slug, chosen);
      made = copyHref(chosen, containerId);
      step = 'done';
    } catch (error) {
      const why = cloneFailureOf(error);
      if (why === 'signedOut') {
        step = 'signedOut';
        return;
      }
      failure = why;
      step = 'failed';
    }
  }

  function nameOf(target: SiteTarget): string {
    return target.kind === 'personal' || target.name === ''
      ? m.site_clone_own_space()
      : target.name;
  }
</script>

<Dialog.Root bind:open>
  <Dialog.Content
    data-testid="site-clone-dialog"
    class="w-[min(28rem,calc(100%-2rem))] max-w-none sm:max-w-none"
    interactOutsideBehavior={step === 'working' ? 'ignore' : 'close'}
    escapeKeydownBehavior={step === 'working' ? 'ignore' : 'close'}
    showCloseButton={step !== 'working'}
  >
    <Dialog.Header>
      <Dialog.Title>{m.site_clone_title()}</Dialog.Title>
      <Dialog.Description class="site-keep">
        {m.site_clone_description({ title: siteTitle })}
      </Dialog.Description>
    </Dialog.Header>

    {#if step === 'loading'}
      <p class="note" role="status">{m.site_loading()}</p>
    {:else if step === 'signedOut'}
      <p class="note keep">{m.site_clone_sign_in_body()}</p>
      <Dialog.Footer>
        <Button variant="ghost" class="roomy:min-h-touch" onclick={() => (open = false)}>
          {m.site_clone_cancel()}
        </Button>
        <Button class="roomy:min-h-touch" data-testid="site-clone-sign-in" onclick={onsignin}>
          {m.site_clone_sign_in()}
        </Button>
      </Dialog.Footer>
    {:else if step === 'done'}
      <p class="note keep" role="status">{m.site_clone_done()}</p>
      <Dialog.Footer>
        <Button variant="ghost" class="roomy:min-h-touch" onclick={() => (open = false)}>
          {m.site_clone_close()}
        </Button>
        <Button href={made} class="roomy:min-h-touch" data-testid="site-clone-open">
          {m.site_clone_open()}
        </Button>
      </Dialog.Footer>
    {:else}
      <form class="grid gap-3" onsubmit={copy}>
        {#if targets.length === 0 && step === 'choose'}
          <p class="note keep">{m.site_clone_no_workspace()}</p>
        {:else}
          <fieldset class="targets" disabled={step === 'working'}>
            <legend class="sr-only">{m.site_clone_workspace()}</legend>
            {#each targets as target (target.id)}
              <label class="target">
                <input type="radio" name="workspace" value={target.id} bind:group={chosen} />
                <span>{nameOf(target)}</span>
              </label>
            {/each}
          </fieldset>
        {/if}
        {#if step === 'failed'}
          <p class="keep text-destructive" role="alert">
            {failure === 'storageFull'
              ? m.site_clone_storage_full()
              : failure === 'gone'
                ? m.site_clone_gone()
                : failure === 'signInAgain'
                  ? m.site_clone_sign_in_again()
                  : m.site_clone_failed()}
          </p>
        {/if}
        <Dialog.Footer>
          <Button
            variant="ghost"
            class="roomy:min-h-touch"
            disabled={step === 'working'}
            onclick={() => (open = false)}
          >
            {m.site_clone_cancel()}
          </Button>
          <Button
            type="submit"
            class="roomy:min-h-touch"
            disabled={!chosen || step === 'working'}
            data-testid="site-clone-confirm"
          >
            {step === 'working' ? m.site_clone_working() : m.site_clone_confirm()}
          </Button>
        </Dialog.Footer>
      </form>
    {/if}
  </Dialog.Content>
</Dialog.Root>

<style>
  .note {
    color: var(--muted-foreground);
  }
  :global(.site-keep),
  .keep {
    word-break: keep-all;
  }
  .targets {
    display: grid;
    gap: 2px;
    max-block-size: 40dvh;
    overflow-y: auto;
    margin: 0;
    padding: 0;
    border: 0;
  }
  .target {
    display: flex;
    align-items: center;
    gap: 0.75rem;
    min-block-size: 44px;
    padding: 0 0.75rem;
    border: 1px solid var(--border);
    border-radius: 6px;
    word-break: keep-all;
  }
  .target:has(input:checked) {
    border-color: var(--foreground);
  }
  .target input {
    accent-color: var(--primary);
  }
</style>
