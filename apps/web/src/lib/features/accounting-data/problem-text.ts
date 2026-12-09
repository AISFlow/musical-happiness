/** What the workbench says of a request that failed (`WorkbenchProblem`). */
import { m } from '$lib/i18n/paraglide/messages.js';

import type { WorkbenchProblem } from './workbench.svelte.ts';

export function problemText(problem: WorkbenchProblem): string {
  switch (problem.kind) {
    case 'draft':
      if (problem.problem === 'variables') return m.accounting_problem_variables();
      return problem.problem === 'period'
        ? m.accounting_problem_period()
        : m.accounting_problem_corp_codes();
    case 'refused':
      if (problem.code === 'licensed_data') return m.accounting_problem_licensed();
      return problem.code
        ? m.accounting_problem_refused({ code: problem.code })
        : m.accounting_problem_refused_plain();
    case 'invalid':
      return m.accounting_problem_invalid();
    case 'forbidden':
      return m.accounting_problem_forbidden();
    case 'storageFull':
      return m.accounting_problem_storage_full();
    case 'rateLimited':
      return m.accounting_problem_rate_limited();
    case 'tooLarge':
      return m.accounting_problem_too_large();
    case 'unavailable':
      return m.accounting_problem_unavailable();
    case 'gone':
      return m.accounting_problem_gone();
    case 'failed':
      return m.accounting_problem_failed();
  }
}
