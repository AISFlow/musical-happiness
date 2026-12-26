/**
 * The cards of a view as rows of cells, once the people they name are known by
 * name and the files they name by theirs: what a CSV file of the view, and the
 * table a reader copies, are written from (csv.ts, table-export.ts).
 */
import { tableRows } from './csv.ts';
import type { DisplayContext } from './format.ts';
import type { ExportCell } from './properties.ts';
import type { Regional } from './regional.ts';
import { isGone, userDisplayName, type UserNames } from './users.ts';
import {
  cardProperty,
  viewQuery,
  type BoardView,
  type Card,
  type PropertyTemplate,
  type PropertyType,
} from './wire.ts';

/** What the rows ask of the open board; the board store answers it. */
export interface RowsBoard {
  readonly boardId: string;
  readonly board: { readonly cardProperties: readonly PropertyTemplate[] } | undefined;
  readonly cardsById: ReadonlyMap<string, Card>;
  readonly workspace: {
    readonly locale: string;
    readonly regional: Pick<Regional, 'timeZone' | 'hourCycle'>;
    readonly me: (UserNames & { readonly id: string }) | undefined;
    readonly backend: {
      fileDetails: (boardId: string, fileId: string) => Promise<{ readonly name: string }>;
    };
    user: (userId: string) => UserNames | undefined;
    learnUsers: (userIds: readonly string[]) => Promise<void>;
    report: (action: 'load', error: unknown) => void;
  };
}

/** The words of the rows, in the reader's language. */
export interface RowWords {
  /** The heading of the title column. */
  title: string;
  /** Someone the board cannot name. */
  unknownPerson: string;
  /** Someone whose account was deleted. */
  deletedPerson: string;
}

/** The name a person is shown by on the board, as a person property shows them. */
function personName({ workspace }: RowsBoard, words: RowWords): (userId: string) => string {
  return (userId) => {
    const user = workspace.user(userId) ?? (userId === workspace.me?.id ? workspace.me : undefined);
    if (!user) return words.unknownPerson;
    // What is left of a deleted account has no name: the card keeps who it was set to.
    return isGone(user) ? words.deletedPerson : userDisplayName(user);
  };
}

/** The identifiers the values of `cards` name in the properties of the kinds of `types`, each once. */
function namedIn(
  cards: readonly Card[],
  templates: readonly PropertyTemplate[],
  types: readonly PropertyType[],
): string[] {
  const named = new Set<string>();
  for (const template of templates) {
    if (!types.includes(template.type)) continue;
    for (const card of cards) {
      const value = cardProperty(card, template.id);
      for (const id of Array.isArray(value) ? value : [value]) {
        if (typeof id === 'string' && id !== '') named.add(id);
      }
    }
  }
  return [...named];
}

/** How many names of files are asked at once. */
const FILES_AT_ONCE = 8;

/** Whether the server says the file is gone, or not this reader's to read. */
function isUnreadable(error: unknown): boolean {
  return error instanceof Error && 'status' in error && [403, 404].includes(Number(error.status));
}

/** The names of the files of `fileIds` that are there; one that is gone has none. */
async function fileNames(
  { boardId, workspace }: RowsBoard,
  fileIds: readonly string[],
): Promise<Map<string, string>> {
  const names = new Map<string, string>();
  for (let at = 0; at < fileIds.length; at += FILES_AT_ONCE) {
    const asked = fileIds.slice(at, at + FILES_AT_ONCE).map(async (fileId) => {
      try {
        const { name } = await workspace.backend.fileDetails(boardId, fileId);
        names.set(fileId, name);
      } catch (error) {
        // Named by its identifier. A failure that does not say so of the file is told as well.
        if (!isUnreadable(error)) workspace.report('load', error);
      }
    });
    await Promise.all(asked);
  }
  return names;
}

/**
 * The heading row and a row a card, in the order of `cards`. `templates` are the
 * board's properties in the order their columns are to stand; those the view
 * shows are written.
 */
export async function viewRows(
  board: RowsBoard,
  view: BoardView,
  cards: readonly Card[],
  words: RowWords,
  templates: readonly PropertyTemplate[] = board.board?.cardProperties ?? [],
): Promise<ExportCell[][]> {
  const { workspace } = board;
  const people = [
    ...cards.flatMap((card) => [card.createdBy, card.modifiedBy]),
    ...namedIn(cards, templates, ['person', 'multiPerson']),
  ];
  const [, files] = await Promise.all([
    workspace.learnUsers(people),
    fileNames(board, namedIn(cards, templates, ['file'])),
  ]);
  const context: DisplayContext = {
    locale: workspace.locale,
    timeZone: workspace.regional.timeZone,
    hourCycle: workspace.regional.hourCycle,
    cardTitle: (cardId) => board.cardsById.get(cardId)?.title,
    personName: personName(board, words),
    fileName: (fileId) => files.get(fileId),
  };
  return tableRows(cards, templates, viewQuery(view), words.title, context);
}
