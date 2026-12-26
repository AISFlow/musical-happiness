/**
 * What says the name of a page without linking it (`getUnlinkedMentions`),
 * read when the reader opens the list, and the links made of it. Made anew
 * for a page that is renamed: what was found says its name of before.
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import { mentionsIn, type BodyMention } from '$lib/logic/wiki-mentions.ts';
import type { UnlinkedMention } from '$lib/state/knowledge-types.ts';
import { problemLine } from '$lib/state/problem-line.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

import { linkable, linkInSource, SourceTexts, sourceOf } from './source-texts.svelte.ts';
import type { Linked, MentionSource } from './source-texts.svelte.ts';

export class PageMentions {
  readonly #workspace: Workspace;
  readonly #pageId: string;
  /** The mentions in each text that says the name, all of them, once it is read. */
  readonly texts: SourceTexts<MentionSource, BodyMention[]>;

  open = $state(false);
  found = $state.raw<readonly UnlinkedMention[] | undefined>();
  /** The text being linked in: one at a time. */
  linking = $state<string | undefined>();
  problem = $state('');
  /** What the last link did, for who does not see the list change. */
  said = $state('');
  #reading = false;

  /** `_name`: what the page is called, for who makes this anew when that changes. */
  constructor(workspace: Workspace, pageId: string, _name: string) {
    this.#workspace = workspace;
    this.#pageId = pageId;
    this.texts = new SourceTexts(workspace.backend, (body, source) =>
      mentionsIn(body, source.term),
    );
  }

  get offered(): boolean {
    return this.#workspace.backend.knowledge !== undefined;
  }

  get #workspaceId(): string {
    return this.#workspace.info?.id ?? '';
  }

  /** Opens or closes the list; the first time it is opened, it is read. */
  async toggle(): Promise<void> {
    this.open = !this.open;
    const { knowledge } = this.#workspace.backend;
    if (!this.open || this.found || this.#reading || !knowledge) return;
    this.#reading = true;
    this.problem = '';
    try {
      const found = await knowledge.unlinkedMentions(this.#workspaceId, this.#pageId);
      this.found = found;
      for (const mention of found) this.texts.want(sourceOf(mention));
    } catch (error) {
      this.problem = problemLine(error, m.knowledge_unlinked_failed);
    } finally {
      this.#reading = false;
    }
  }

  /**
   * Links the first mention in the text, or all of them, and gives what became
   * of it; none where nothing was linked, which is told. A text with nothing
   * more to link leaves the list.
   */
  async link(mention: UnlinkedMention, which: 'first' | 'all'): Promise<Linked | undefined> {
    if (this.linking !== undefined) return undefined;
    this.linking = mention.sourceId;
    [this.problem, this.said] = ['', ''];
    const source = sourceOf(mention);
    const { backend } = this.#workspace;
    try {
      const done = await linkInSource(backend, this.#workspaceId, this.#pageId, source, which);
      const { linked, body } = done;
      const left = body === undefined ? [] : this.texts.hold(source, body);
      if (linked === 0) {
        this.problem = m.wiki_mention_changed();
        return undefined;
      }
      if (linkable(source.kind, left) === 0) {
        this.found = this.found?.filter((each) => each.sourceId !== mention.sourceId);
      }
      const title = mention.sourceTitle || m.editor_reference_untitled();
      this.said = m.wiki_mentions_linked({ count: linked, title });
      return done;
    } catch (error) {
      this.problem = problemLine(error, m.knowledge_mention_not_linked);
      return undefined;
    } finally {
      this.linking = undefined;
    }
  }
}
