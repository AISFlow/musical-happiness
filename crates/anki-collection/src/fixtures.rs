//! Collections the tests write: SQLite databases a script makes, with none of the
//! reader's limits, and two whose b-trees no SQLite writes, their pages written here.
//! Built with `test-util` alone; SQLite runs in the process of the test.

use rusqlite::Connection;

/// The size of the pages of the collections written here.
const PAGE: usize = 4096;

/// The note types of the collections of the tests: one, of a Front and a Back.
pub const MODELS: &str = r#"{"1":{"type":0,"flds":[{"name":"Front","ord":0},{"name":"Back","ord":1}],"tmpls":[{"qfmt":"{{Front}}","afmt":"{{Back}}","ord":0}]}}"#;

/// The four tables of a collection, with the columns Anki's have that are read, and
/// its `col` row.
pub fn tables() -> String {
    format!(
        "CREATE TABLE col (id integer primary key, crt integer, models text, decks text);
         CREATE TABLE notes (id integer primary key, mid integer, tags text, flds text);
         CREATE TABLE cards (id integer primary key, nid integer, did integer, ord integer, type integer, queue integer, due integer, ivl integer, factor integer, reps integer, lapses integer);
         CREATE TABLE revlog (id integer primary key, cid integer);
         INSERT INTO col VALUES (1, 0, {}, '{{\"1\":{{\"name\":\"Default\"}}}}');",
        quoted(MODELS)
    )
}

/// Note 10, `front` and `back`, tagged `tag`.
const NOTE: &str = "INSERT INTO notes VALUES (10, 1, 'tag', 'front' || char(31) || 'back');";

/// Card 100, of note 10 in deck 1.
const CARD: &str = "INSERT INTO cards VALUES (100, 10, 1, 0, 0, 0, 0, 0, 0, 0, 0);";

/// A collection of one note and its card, as plain as Anki's: two reviews of the card
/// (5 and 7) and one of no card of the deck.
pub fn base() -> String {
    format!(
        "{}\n{NOTE}\n{CARD}
         INSERT INTO revlog VALUES (5, 100);
         INSERT INTO revlog VALUES (7, 100);
         INSERT INTO revlog VALUES (9, 999);",
        tables()
    )
}

/// `text` as an SQL string.
pub fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

/// The bytes of the database `script` makes.
///
/// # Panics
///
/// If the script fails.
pub fn database(script: &str) -> Vec<u8> {
    let mut conn = Connection::open_in_memory().expect("a database in memory");
    conn.execute_batch(script)
        .expect("the script of the collection");
    serialized(&mut conn)
}

fn serialized(conn: &mut Connection) -> Vec<u8> {
    conn.serialize(rusqlite::MAIN_DB)
        .expect("the database's bytes")
        .to_vec()
}

/// The reviewer's collection (R2 N1): its cards' b-tree is `depth` interior pages, each
/// of whose 580 cells and right child point at the next, down to one leaf of one card.
/// A scan finds that card 581 to the power `depth` times; the file has 44 KiB at depth
/// 5.
pub fn shared_btree(depth: u32) -> Vec<u8> {
    grafted(&format!("{}\n{NOTE}", tables()), "cards", |first| {
        let mut pages = Vec::new();
        for level in 0..depth {
            let next = first + level + 1;
            let mut cell = next.to_be_bytes().to_vec();
            cell.extend(varint(1));
            pages.push(page(0x05, &vec![cell; 580], Some(next)));
        }
        // Card 1 of note 10 in deck 1, its id its rowid: the rest of its values 0.
        let record = [12, 0, 1, 1, 8, 8, 8, 8, 8, 8, 8, 8, 10, 1];
        let mut cell = varint(as_u64(record.len()));
        cell.extend(varint(1));
        cell.extend(record);
        pages.push(page(0x0D, &[cell], None));
        (pages, 0)
    })
}

/// A collection of `notes` notes (more than 8), each of whose fields is `chain_pages`
/// overflow pages long (at most 255), and all of which share one chain of them (R1's
/// probe): the notes read `notes` times what the file holds of them.
///
/// # Panics
///
/// Past those bounds.
pub fn shared_overflow(notes: u32, chain_pages: u32) -> Vec<u8> {
    // A cell of a table's leaf keeps 489 bytes of its payload on its page when the rest
    // is whole overflow pages, each of 4,092 bytes after its link.
    const LOCAL: usize = 489;
    const OVERFLOW: usize = PAGE - 4;
    assert!(notes > 8 && chain_pages <= 255, "a chain SQLite reads");
    let payload = LOCAL + OVERFLOW * usize::try_from(chain_pages).expect("a u32 is a usize");
    // The record: its header (its size, a null id, a one-byte `mid`, empty tags, the
    // fields), `mid` = 1, the fields of `x`.
    let (header, _fields) = (1..=4)
        .find_map(|width: usize| {
            let fields = payload - 4 - width - 1;
            let serial = varint(13 + 2 * as_u64(fields));
            (serial.len() == width).then(|| {
                let mut header = vec![u8::try_from(4 + width).expect("a short header"), 0, 1, 13];
                header.extend(serial);
                (header, fields)
            })
        })
        .expect("a header for the fields");
    let mut local = header;
    local.push(1);
    local.resize(LOCAL, b'x');
    grafted(&format!("{}\n{CARD}", tables()), "notes", |first| {
        let mut pages = Vec::new();
        for link in 0..chain_pages {
            let next = if link + 1 < chain_pages {
                first + link + 1
            } else {
                0
            };
            let mut overflow = next.to_be_bytes().to_vec();
            overflow.resize(PAGE, b'x');
            pages.push(overflow);
        }
        let leaves: Vec<Vec<Vec<u8>>> = (1..=u64::from(notes))
            .map(|rowid| {
                let mut cell = varint(as_u64(payload));
                cell.extend(varint(rowid));
                cell.extend(&local);
                cell.extend(first.to_be_bytes());
                cell
            })
            .collect::<Vec<_>>()
            .chunks(8)
            .map(<[Vec<u8>]>::to_vec)
            .collect();
        let first_leaf = first + chain_pages;
        let mut keys = Vec::new();
        for (index, cells) in leaves.iter().enumerate() {
            pages.push(page(0x0D, cells, None));
            let leaf = first_leaf + u32::try_from(index).expect("a page number");
            keys.push((leaf, as_u64((index + 1) * 8)));
        }
        let (right, _) = keys.pop().expect("a leaf");
        let cells: Vec<Vec<u8>> = keys
            .into_iter()
            .map(|(leaf, key)| {
                let mut cell = leaf.to_be_bytes().to_vec();
                cell.extend(varint(key));
                cell
            })
            .collect();
        pages.push(page(0x05, &cells, Some(right)));
        let root = u32::try_from(pages.len() - 1).expect("a page number");
        (pages, root)
    })
}

/// The database `script` makes, `table`'s b-tree replaced by the pages `pages` gives
/// for the number of the first page past the database: they are put there, and the
/// table's root is the one of them it says.
fn grafted(script: &str, table: &str, pages: impl FnOnce(u32) -> (Vec<Vec<u8>>, u32)) -> Vec<u8> {
    let mut conn = Connection::open_in_memory().expect("a database in memory");
    conn.execute_batch(&format!("PRAGMA page_size = {PAGE};\n{script}"))
        .expect("the script of the collection");
    let count = |conn: &Connection| -> u32 {
        conn.query_row("PRAGMA page_count", [], |row| row.get(0))
            .expect("its pages")
    };
    let before = count(&conn);
    let (new, root) = pages(before + 1);
    conn.execute_batch(&format!(
        "PRAGMA writable_schema = ON;
         UPDATE sqlite_schema SET rootpage = {} WHERE name = '{table}';
         PRAGMA writable_schema = OFF;",
        before + 1 + root
    ))
    .expect("the table's root moved");
    assert_eq!(count(&conn), before, "moving the root adds no page");
    let mut bytes = serialized(&mut conn);
    for page in new {
        assert_eq!(page.len(), PAGE, "a page");
        bytes.extend(page);
    }
    let total = u32::try_from(bytes.len() / PAGE).expect("a page count");
    bytes[28..32].copy_from_slice(&total.to_be_bytes());
    bytes
}

/// A page of a table's b-tree, of `kind` (`0x05` interior, `0x0D` leaf), holding
/// `cells`, and an interior page's right child.
fn page(kind: u8, cells: &[Vec<u8>], right: Option<u32>) -> Vec<u8> {
    let header = if right.is_some() { 12 } else { 8 };
    let mut page = vec![0_u8; PAGE];
    page[0] = kind;
    let count = u16::try_from(cells.len()).expect("a count of cells");
    page[3..5].copy_from_slice(&count.to_be_bytes());
    if let Some(right) = right {
        page[8..12].copy_from_slice(&right.to_be_bytes());
    }
    let mut content = PAGE;
    for (index, cell) in cells.iter().enumerate() {
        content -= cell.len();
        page[content..content + cell.len()].copy_from_slice(cell);
        let pointer = header + 2 * index;
        let offset = u16::try_from(content).expect("an offset in the page");
        page[pointer..pointer + 2].copy_from_slice(&offset.to_be_bytes());
    }
    assert!(
        header + 2 * cells.len() <= content,
        "the cells fit the page"
    );
    let start = u16::try_from(content).expect("an offset in the page");
    page[5..7].copy_from_slice(&start.to_be_bytes());
    page
}

/// `value` as SQLite's varint, below 2⁵⁶.
fn varint(value: u64) -> Vec<u8> {
    assert!(value < 1 << 56, "a varint of at most eight bytes");
    let seven = |value: u64| u8::try_from(value & 0x7f).expect("seven bits");
    let mut bytes = vec![seven(value)];
    let mut rest = value >> 7;
    while rest > 0 {
        bytes.push(seven(rest) | 0x80);
        rest >>= 7;
    }
    bytes.reverse();
    bytes
}

fn as_u64(value: usize) -> u64 {
    u64::try_from(value).expect("a usize is a u64")
}
