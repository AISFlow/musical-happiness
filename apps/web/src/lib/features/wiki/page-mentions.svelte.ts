/**
 * What says the name of a page without linking it (`getUnlinkedMentions`),
 * read when the reader opens the list, and the links made of it. Made anew
 * for a page that is renamed: what was found says its name of before.
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import type { UnlinkedMention } from '$lib/state/knowledge-types.ts';
import { problemLine } from '$lib/state/problem-line.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

import { linkInSource, SourceTexts, sourceOf, tellMentions } from './source-texts.svelte.ts';
import type { Linked, LinkTarget, MentionSource, ToldMentions } from './source-texts.svelte.ts';

export class PageMentions {
  readonly #workspace: Workspace;
  readonly #target: LinkTarget;
  /** What each text that is listed says of the page, once it is read. */
  texts: SourceTexts<MentionSource, ToldMentions>;

  open = $state(false);
  found = $state.raw<readonly UnlinkedMention[] | undefined>();
  /** The text being linked in: one at a time. */
  linking = $state<string | undefined>();
  problem = $state('');
  /** What the last link did, for who does not see the list change. */
  said = $state('');
  #reading = false;
  #closed = false;

  /** `_name`: what the page is called, for who makes this anew when that changes. */
  constructor(workspace: Workspace, target: LinkTarget, _name: string) {
    this.#workspace = workspace;
    this.#target = target;
    this.texts = $state.raw(new SourceTexts(workspace.backend, tellMentions));
  }

  get offered(): boolean {
    return this.#workspace.backend.knowledge !== undefined;
  }

  get #workspaceId(): string {
    return this.#workspace.info?.id ?? '';
  }

  /** Nobody looks any more: a list that comes later is not taken, and no text of it is read. */
  close(): void {
    this.#closed = true;
    this.texts.close();
  }

  /** Opens or closes the list; the first time it is opened, it is read. */
  async toggle(): Promise<void> {
    this.open = !this.open;
    if (!this.open || this.found) return;
    this.problem = '';
    await this.#read();
  }

  /** Reads the list, and each text of it anew: one read before was read for a name of before. */
  async #read(): Promise<void> {
    const { knowledge } = this.#workspace.backend;
    if (this.#reading || !knowledge) return;
    this.#reading = true;
    try {
      const found = await knowledge.unlinkedMentions(this.#workspaceId, this.#target.pageId);
      if (this.#closed) return;
      this.texts.close();
      this.texts = new SourceTexts(this.#workspace.backend, tellMentions);
      this.found = found;
      for (const mention of found) this.texts.want(sourceOf(mention));
    } catch (error) {
      this.problem = problemLine(error, m.knowledge_unlinked_failed);
    } finally {
      this.#reading = false;
    }
  }

  /**
   * Links one mention in the text (`which` of those told), or all of them, and gives what became
   * of it; none where nothing was linked, which is told. A text with nothing
   * more to link leaves the list; where the page is no longer called what the
   * text says, the list is read anew. Where somebody changed what is linked since it was
   * told, nothing is written: the text is told as it is now, to be looked at and linked
   * again. Nor is anything where the text could not be read to be told: it is read first.
   * One that is still being read is told in a moment, and waits for that.
   */
  async link(mention: UnlinkedMention, which: number | 'all'): Promise<Linked | undefined> {
    const source = sourceOf(mention);
    const told = this.texts.of(source.id);
    if (this.linking !== undefined || told === undefined) return undefined;
    this.linking = mention.sourceId;
    [this.problem, this.said] = ['', ''];
    const { backend } = this.#workspace;
    try {
      if (told === 'failed') {
        const { links } = await this.texts.read(source);
        this.problem = links > 0 ? m.wiki_mention_unread() : m.wiki_mention_changed();
        return undefined;
      }
      const chosen = { which, told };
      const done = await linkInSource(backend, this.#workspaceId, this.#target, source, chosen);
      if (done.renamed) {
        this.problem = m.wiki_mention_renamed({ name: source.term });
        await this.#read();
        return undefined;
      }
      const { linked, body } = done;
      const left = body === undefined ? 0 : this.texts.hold(source, body).links;
      if (linked === 0) {
        this.problem = left > 0 ? m.wiki_mention_conflict() : m.wiki_mention_changed();
        return undefined;
      }
      if (left === 0) {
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
