/** Where a page is among the pages of its wiki: those above it, and those beside it. */
import type { PageTreeNode, PlacedPage } from './page-tree.ts';

export interface Neighbors<P extends PlacedPage> {
  /** The pages it is below, the one at the top of the wiki first. */
  readonly above: readonly P[];
  /** The pages of the same parent, itself among them, in their order. */
  readonly siblings: readonly P[];
  /** Its place among them, from 0. */
  readonly at: number;
}

/** The neighbors of the page in the tree as it is drawn; none for a page not in it. */
export function neighborsOf<P extends PlacedPage>(
  tree: readonly PageTreeNode<P>[],
  pageId: string,
): Neighbors<P> | undefined {
  const at = tree.findIndex((node) => node.page.id === pageId);
  if (at !== -1) return { above: [], siblings: tree.map((node) => node.page), at };
  for (const node of tree) {
    const found = neighborsOf(node.children, pageId);
    if (found) return { ...found, above: [node.page, ...found.above] };
  }
  return undefined;
}
