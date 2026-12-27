/**
 * The pages of a published site in the order they are read, for the steps to the one
 * before and the one after at the foot of a page: each page, then those below it, as the
 * table of contents lists them with every branch unfolded. What the contents fold away
 * is read too; what the site does not list is nowhere in it.
 */
import { pageRows, type PageTreeNode, type PlacedPage } from './page-tree.ts';

export type SiteStep = 'previous' | 'next';

/** The pages of `tree`, each before those below it. */
export function readingOrder<P extends PlacedPage>(tree: readonly PageTreeNode<P>[]): P[] {
  return pageRows(tree, () => true).map((row) => row.page);
}

/** The pages read before and after `pageId`; neither where the site does not list it. */
export function stepsFrom<P extends PlacedPage>(
  order: readonly P[],
  pageId: string | undefined,
): Partial<Record<SiteStep, P>> {
  const at = order.findIndex((page) => page.id === pageId);
  if (at === -1) return {};
  const [previous, next] = [order[at - 1], order[at + 1]];
  return { ...(previous && { previous }), ...(next && { next }) };
}
