<!--
  The end of the organization screen, fetched as its own chunk (`OrgPage.svelte`):
  whether the organization requires passkeys of its administrators (an Enterprise
  plan's, turned on and off with a passkey), and deleting it. Deleting asks its name
  typed out and a step-up of the session; its workspaces close at once for everyone,
  and it is removed for good after the days of grace, during which an administrator
  takes it back from the banner of the app. The server's first organization cannot
  be deleted, and says so.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { isBackendError } from '$lib/state/backend.ts';
  import type { OrgDeletion, OrgPasskeyPolicy, Security } from '$lib/state/security.ts';
  import { securityProblem } from '$lib/state/security-words.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Input } from '$lib/ui/input/index.js';
  import { Switch } from '$lib/ui/switch/index.js';

  interface Props {
    orgId: string;
    security: () => Promise<Security>;
    /** Does it; where the server asks the session to step up first, asks the reader for that. */
    guarded: <T>(action: () => Promise<T>) => Promise<T>;
    /** The organization waits to be deleted now: it is no longer the reader's to administer. */
    onDeleted: () => void;
  }

  let { orgId, security, guarded, onDeleted }: Props = $props();

  const uid = $props.id();
  let deletion = $state.raw<OrgDeletion | undefined>(undefined);
  let policy = $state.raw<OrgPasskeyPolicy | undefined>(undefined);
  let unread = $state(false);
  let problem = $state('');
  let working = $state(false);
  let typed = $state('');

  async function load(): Promise<void> {
    unread = false;
    try {
      const calls = await security();
      [deletion, policy] = await Promise.all([
        calls.orgDeletion(orgId),
        calls.orgPasskeyPolicy(orgId),
      ]);
    } catch {
      unread = true;
    }
  }

  $effect(() => {
    void load();
  });

  /** Does `change` after any step-up it asks; says what refused it. */
  async function act(change: (calls: Security) => Promise<unknown>): Promise<boolean> {
    if (working) return false;
    working = true;
    problem = '';
    try {
      const calls = await security();
      await guarded(() => change(calls));
      return true;
    } catch (error) {
      problem =
        isBackendError(error) && error.status === 400
          ? m.org_delete_wrong_name()
          : securityProblem(error);
      return false;
    } finally {
      working = false;
    }
  }

  async function requirePasskeys(required: boolean): Promise<void> {
    const done = await act(async (calls) => {
      policy = await calls.setOrgPasskeyPolicy(orgId, required);
    });
    // Refused: the switch shows what the server has.
    if (!done) await load();
  }

  async function remove(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    const name = typed.trim();
    if (name !== deletion?.name) {
      problem = m.org_delete_wrong_name();
      return;
    }
    if (await act((calls) => calls.scheduleOrgDeletion(orgId, name))) onDeleted();
  }
</script>

<section class="flex flex-col gap-3" aria-labelledby="{uid}-title" data-testid="org-danger-zone">
  <h2 id="{uid}-title" class="text-base font-semibold">{m.org_danger_title()}</h2>
  <p class="text-sm text-destructive empty:hidden" role="alert" data-testid="org-danger-problem">
    {problem}
  </p>
  {#if unread}
    <div class="flex items-center gap-3">
      <p class="min-w-0 flex-1 text-sm" role="alert">{m.app_problem_load()}</p>
      <Button variant="outline" class="roomy:min-h-touch" onclick={() => void load()}>
        {m.app_retry()}
      </Button>
    </div>
  {:else if deletion === undefined || policy === undefined}
    <p class="text-sm text-muted-foreground" role="status">{m.app_loading()}</p>
  {:else}
    {@const shown = deletion}
    <label class="flex items-start gap-3 rounded-md border px-3 py-2">
      <span class="min-w-0 flex-1">
        <span class="block">{m.org_passkey_policy_title()}</span>
        <span class="block text-xs text-muted-foreground">
          {policy.canRequire ? m.org_passkey_policy_info() : m.org_passkey_policy_plan()}
        </span>
      </span>
      {#key policy}
        <Switch
          checked={policy.required}
          disabled={working || (!policy.canRequire && !policy.required)}
          data-testid="org-passkey-policy"
          onCheckedChange={(on: boolean) => void requirePasskeys(on)}
        />
      {/key}
    </label>
    <div class="grid gap-2 rounded-md border border-destructive/50 px-3 py-2">
      <h3 class="font-medium">{m.org_delete_title()}</h3>
      {#if shown.refusal}
        <p class="text-sm text-muted-foreground" data-testid="org-delete-refused">
          {m.org_delete_refused()}
        </p>
      {:else}
        <p class="text-xs text-muted-foreground">{m.org_delete_info({ days: shown.graceDays })}</p>
        <form class="flex flex-wrap items-end gap-2" onsubmit={(event) => void remove(event)}>
          <div class="grid min-w-0 flex-1 gap-1">
            <label for="{uid}-name" class="text-sm">
              {m.org_delete_type_name({ name: shown.name })}
            </label>
            <Input
              id="{uid}-name"
              bind:value={typed}
              autocomplete="off"
              spellcheck={false}
              class="text-base md:text-sm roomy:h-touch"
              data-testid="org-delete-name"
            />
          </div>
          <Button
            type="submit"
            variant="destructive"
            class="roomy:min-h-touch"
            disabled={working || typed.trim() !== shown.name}
            data-testid="org-delete"
          >
            {m.org_delete_submit()}
          </Button>
        </form>
      {/if}
    </div>
  {/if}
</section>
