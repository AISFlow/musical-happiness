<!--
  The secret modules of the organization shown in the plans tab of `/admin`: the
  accounting data module (its page, and the academic and filing studios of the bodies),
  off until the operator turns it on, with a reason of 1-500 characters that the server
  records. No tier turns it on.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { isBackendError } from '$lib/state/problems.ts';
  import type {
    OperatorSecretModules,
    OperatorSecretModulesRequest,
  } from '$lib/state/plan-types.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Input } from '$lib/ui/input/index.js';
  import { Label } from '$lib/ui/label/index.js';
  import { Switch } from '$lib/ui/switch/index.js';

  import { operatorErrorMessage } from './operator-export.ts';

  interface Props {
    modules: OperatorSecretModules;
    switchSecret: (
      request: OperatorSecretModulesRequest,
    ) => Promise<OperatorSecretModules | undefined>;
  }

  let { modules, switchSecret }: Props = $props();

  /** The most characters of a reason, as the server takes them. */
  const REASON_MAX = 500;
  const uid = $props.id();

  // The form starts from what was read; `PlansTab` keys it by the organization.
  // svelte-ignore state_referenced_locally
  let enabled = $state(modules.secretAccountingEnabled);
  let reason = $state('');
  let working = $state(false);
  let problem = $state('');
  let saved = $state(false);

  function problemOf(error: unknown): string {
    if (isBackendError(error) && error.status === 400) {
      return error.refusalAt('/reason')?.reason === 'required'
        ? m.operator_reason_required()
        : m.operator_err_validation();
    }
    return operatorErrorMessage(error);
  }

  async function save(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (working) return;
    saved = false;
    const said = reason.trim();
    if (said === '') {
      problem = m.operator_reason_required();
      document.getElementById(`${uid}-reason`)?.focus();
      return;
    }
    working = true;
    problem = '';
    try {
      const set = await switchSecret({ secretAccountingEnabled: enabled, reason: said });
      if (set) {
        enabled = set.secretAccountingEnabled;
        saved = true;
        reason = '';
      }
    } catch (error) {
      problem = problemOf(error);
    } finally {
      working = false;
    }
  }
</script>

<form
  class="grid gap-4 rounded-lg border bg-card p-5"
  aria-labelledby="{uid}-title"
  onsubmit={save}
  data-testid="operator-secret-modules"
>
  <div class="grid gap-1">
    <h2 id="{uid}-title" class="text-base font-semibold">{m.operator_secret_title()}</h2>
    <p class="text-sm text-muted-foreground">{m.operator_secret_description()}</p>
  </div>
  <label class="flex items-center gap-2 text-sm roomy:min-h-touch">
    <Switch
      checked={enabled}
      onCheckedChange={(checked: boolean) => {
        enabled = checked;
        saved = false;
      }}
      disabled={working}
      data-testid="operator-secret-accounting"
    />
    <span>{m.operator_secret_accounting()}</span>
  </label>
  <div class="grid gap-1.5">
    <Label for="{uid}-reason">{m.operator_reason_label()}</Label>
    <Input
      id="{uid}-reason"
      bind:value={reason}
      maxlength={REASON_MAX}
      disabled={working}
      placeholder={m.operator_secret_reason_placeholder()}
      data-testid="operator-secret-reason"
      class="roomy:h-touch roomy:text-base"
    />
  </div>
  <div class="flex flex-wrap items-center gap-2">
    <Button
      type="submit"
      class="roomy:min-h-touch"
      disabled={working}
      data-testid="operator-secret-save"
    >
      {working ? m.operator_working() : m.operator_secret_save()}
    </Button>
    {#if problem}
      <p class="text-sm text-destructive" role="alert" data-testid="operator-secret-problem">
        {problem}
      </p>
    {:else if saved}
      <p class="text-sm" role="status" data-testid="operator-secret-saved">
        {enabled ? m.operator_secret_saved_on() : m.operator_secret_saved_off()}
      </p>
    {/if}
  </div>
</form>
