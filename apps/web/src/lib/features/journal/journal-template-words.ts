/** The templates of a journal's entries in the reader's language. */
import type { DocNode } from '$lib/editor/schema.ts';
import { m } from '$lib/i18n/paraglide/messages.js';
import {
  templateBlocks,
  type JournalSection,
  type JournalTemplate,
} from '$lib/logic/journal-templates.ts';

export const TEMPLATE_NAMES: Record<JournalTemplate, () => string> = {
  experiment: m.journal_template_experiment,
  log: m.journal_template_log,
  literature: m.journal_template_literature,
  decision: m.journal_template_decision,
};

export const SECTION_NAMES: Record<JournalSection, () => string> = {
  objective: m.journal_template_objective,
  hypothesis: m.journal_template_hypothesis,
  method: m.journal_template_method,
  observations: m.journal_template_observations,
  conclusion: m.journal_template_conclusion,
  focus: m.journal_template_focus,
  progress: m.journal_template_progress,
  blockers: m.journal_template_blockers,
  next_steps: m.journal_template_next_steps,
  source: m.journal_template_source,
  key_claims: m.journal_template_key_claims,
  evidence: m.journal_template_evidence,
  relevance: m.journal_template_relevance,
  context: m.journal_template_context,
  options: m.journal_template_options,
  decision: m.journal_template_decision_section,
  consequences: m.journal_template_consequences,
};

export const templateContent = (template: JournalTemplate): DocNode[] =>
  templateBlocks(template, (section) => SECTION_NAMES[section]());
