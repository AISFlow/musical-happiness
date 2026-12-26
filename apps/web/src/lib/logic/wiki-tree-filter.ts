/**
 * The tree of a wiki narrowed to the pages whose name has what was typed, and
 * the pages they are below, so that each is seen where it is. Which branches
 * the reader has open is no part of it, and is left as it is.
 */
import type { PageRow, PageTreeNode, PlacedPage } from './page-tree.ts';
import { hasText } from './wiki-text-match.ts';

export interface FilteredTree<P extends PlacedPage> {
  /** The pages that match and those above them, in the order of the tree; none folds. */
  readonly rows: PageRow<P>[];
  /** The pages that match. */
  readonly matches: ReadonlySet<string>;
}

export function filterTree<P extends PlacedPage>(
  tree: readonly PageTreeNode<P>[],
  query: string,
  nameOf: (page: P) => string,
): FilteredTree<P> {
  const matches = new Set<string>();
  const walk = (nodes: readonly PageTreeNode<P>[], depth: number, parentId?: string) =>
    nodes.flatMap(({ page, children }, at): PageRow<P>[] => {
      const matched = hasText(nameOf(page), query);
      if (matched) matches.add(page.id);
      const below = walk(children, depth + 1, page.id);
      if (!matched && below.length === 0) return [];
      const place = { position: at + 1, siblings: nodes.length };
      return [{ page, depth, hasChildren: false, open: false, parentId, ...place }, ...below];
    });
  return { rows: walk(tree, 0), matches };
}
