//! What a statement of the store writes and names, read from its text as SQL reads it:
//! comments, string literals, dollar quotes and quoted identifiers are what they are,
//! not words.
//!
//! [`written`] gives the tables a statement writes: the target of each `INSERT`,
//! `REPLACE`, `UPDATE`, `DELETE`, `MERGE`, `TRUNCATE`, `COPY … FROM`, and of table
//! DDL. A statement whose writing verb names no table this reader can place, whose
//! text it cannot read to the end, or which begins with a verb it does not know is
//! [`Written::Unknown`]: whoever keeps reads in step with writes moves every revision
//! for it ([`crate::visibility`], [`crate::revisions`]).

mod tokens;

use self::tokens::{Token, tokens};

/// What the store's statement writes, by its text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Written {
    /// The tables it writes, unqualified and in lowercase, each once: none for a
    /// statement that writes no row (a `SELECT … FOR UPDATE`, a `SAVEPOINT`).
    Tables(Vec<String>),
    /// A statement that may write a table this reader cannot name.
    Unknown,
}

impl Written {
    /// Whether it writes one of `tables`, or may write any table.
    #[must_use]
    pub(crate) fn touches(&self, tables: &[&str]) -> bool {
        match self {
            Self::Tables(written) => written
                .iter()
                .any(|table| tables.iter().any(|name| table == name)),
            Self::Unknown => true,
        }
    }
}

/// The tables `text` writes.
#[must_use]
pub(crate) fn written(text: &str) -> Written {
    let Some(tokens) = tokens(text) else {
        return Written::Unknown;
    };
    let mut tables = Vec::new();
    for statement in tokens.split(|token| *token == Token::Punct(';')) {
        if !statement_targets(statement, &mut tables) {
            return Written::Unknown;
        }
    }
    Written::Tables(tables)
}

/// The words and quoted identifiers of `text` in lowercase, in order: every name it
/// mentions, keywords among them, and nothing of its literals and comments. `None` if
/// the text cannot be read to its end (a literal, a quote or a comment left open).
#[must_use]
pub(crate) fn names(text: &str) -> Option<Vec<String>> {
    Some(
        tokens(text)?
            .into_iter()
            .filter_map(|token| match token {
                Token::Word(word) => Some(word.to_ascii_lowercase()),
                Token::Quoted(name) => Some(name.to_ascii_lowercase()),
                Token::Punct(_) | Token::Other => None,
            })
            .collect(),
    )
}

/// The table `text` inserts into, if it is one `INSERT` that writes no other table.
#[must_use]
pub(crate) fn inserts_only(text: &str) -> Option<String> {
    let tokens = tokens(text)?;
    let statements = tokens
        .split(|token| *token == Token::Punct(';'))
        .filter(|statement| !statement.is_empty())
        .count();
    if statements != 1 || !tokens.first()?.is("insert") {
        return None;
    }
    let [table] = insert_target(&tokens, 0)?.try_into().ok()?;
    (written(text) == Written::Tables(vec![table.clone()])).then_some(table)
}

/// Whether `text` deletes rows of `table`: a `DELETE FROM` or a `TRUNCATE` of it, or a
/// text this reader cannot place.
#[must_use]
pub(crate) fn deletes_from(text: &str, table: &str) -> bool {
    let Some(tokens) = tokens(text) else {
        return true;
    };
    if written(text) == Written::Unknown {
        return true;
    }
    tokens.iter().enumerate().any(|(at, token)| {
        let targets = if token.is("delete") {
            delete_target(&tokens, at)
        } else if token.is("truncate") {
            truncate_targets(&tokens, at)
        } else {
            None
        };
        targets.is_some_and(|targets| targets.iter().any(|target| target == table))
    })
}

/// Whether `text` is one statement that sets only `columns` of a row of `table`:
/// `UPDATE <table> SET <column> = … [, <column> = …] [WHERE …] [RETURNING …]`, with
/// every assignment at the top level one of `columns`.
#[must_use]
pub(crate) fn only_sets(text: &str, table: &str, columns: &[&str]) -> bool {
    let Some(tokens) = tokens(text) else {
        return false;
    };
    let statements = tokens
        .split(|token| *token == Token::Punct(';'))
        .filter(|statement| !statement.is_empty())
        .count();
    if statements != 1 || !matches!(tokens.first(), Some(token) if token.is("update")) {
        return false;
    }
    let Some((target, mut at)) = name_at(&tokens, 1) else {
        return false;
    };
    if target != table || !tokens.get(at).is_some_and(|token| token.is("set")) {
        return false;
    }
    at += 1;
    let mut depth = 0_usize;
    let mut expects_column = true;
    for token in &tokens[at..] {
        if depth == 0 && (token.is("where") || token.is("returning")) {
            break;
        }
        match token {
            Token::Punct('(') => depth += 1,
            Token::Punct(')') => depth = depth.saturating_sub(1),
            Token::Punct(',') if depth == 0 => {
                expects_column = true;
                continue;
            }
            _ => {}
        }
        if expects_column {
            let column = match token {
                Token::Word(word) => word.to_ascii_lowercase(),
                Token::Quoted(name) => name.to_ascii_lowercase(),
                Token::Punct(_) | Token::Other => return false,
            };
            if !columns.contains(&column.as_str()) {
                return false;
            }
            expects_column = false;
        }
    }
    !expects_column
}

/// The name at `at`, unqualified and in lowercase, and the index after it: `schema.t`
/// and `"schema"."t"` are `t`.
fn name_at(tokens: &[Token<'_>], at: usize) -> Option<(String, usize)> {
    let mut last = match tokens.get(at)? {
        Token::Word(word) => word.to_ascii_lowercase(),
        Token::Quoted(name) => name.to_ascii_lowercase(),
        Token::Punct(_) | Token::Other => return None,
    };
    let mut next = at + 1;
    while tokens.get(next) == Some(&Token::Punct('.'))
        && tokens.get(next + 1).is_some_and(Token::is_name)
    {
        last = match &tokens[next + 1] {
            Token::Word(word) => word.to_ascii_lowercase(),
            Token::Quoted(name) => name.to_ascii_lowercase(),
            Token::Punct(_) | Token::Other => return None,
        };
        next += 2;
    }
    Some((last, next))
}

/// The verbs a statement may begin with that this reader knows: those that write, read
/// by [`statement_targets`], and those that write no row.
const KNOWN_HEADS: [&str; 30] = [
    "select",
    "with",
    "values",
    "explain",
    "table",
    "insert",
    "replace",
    "update",
    "delete",
    "merge",
    "truncate",
    "copy",
    "alter",
    "drop",
    "create",
    "set",
    "show",
    "reset",
    "begin",
    "start",
    "commit",
    "end",
    "rollback",
    "abort",
    "savepoint",
    "release",
    "pragma",
    "analyze",
    "vacuum",
    "lock",
];

/// Adds what one statement writes to `tables`; `false` if it may write what this
/// reader cannot name.
fn statement_targets(statement: &[Token<'_>], tables: &mut Vec<String>) -> bool {
    match statement.first() {
        None | Some(Token::Punct('(')) => {}
        Some(head) if KNOWN_HEADS.iter().any(|known| head.is(known)) => {}
        Some(_) => return false,
    }
    let mut push = |table: String| {
        if !tables.contains(&table) {
            tables.push(table);
        }
    };
    for (at, token) in statement.iter().enumerate() {
        let Token::Word(word) = token else { continue };
        let before = at.checked_sub(1).and_then(|before| statement.get(before));
        // What a `MERGE` does when it matches (`THEN UPDATE`, `THEN INSERT`, `THEN
        // DELETE`) and an `INSERT` on a conflict (`DO UPDATE`) write the target already
        // named; a lock (`FOR UPDATE`, `FOR NO KEY UPDATE`) and what a key does
        // (`ON DELETE`, `ON UPDATE`) write nothing.
        if before.is_some_and(|before| {
            ["then", "do", "for", "key", "on"]
                .iter()
                .any(|word| before.is(word))
        }) {
            continue;
        }
        let target = match word.to_ascii_lowercase().as_str() {
            "insert" => insert_target(statement, at),
            "replace" => match statement.get(at + 1) {
                Some(next) if next.is("into") => {
                    name_at(statement, at + 2).map(|(name, _)| vec![name])
                }
                // `replace(…)`, and `OR REPLACE` of an `INSERT` or an `UPDATE`.
                Some(Token::Punct('(')) => continue,
                _ if before.is_some_and(|before| before.is("or")) => continue,
                _ => None,
            },
            "update" => update_target(statement, at),
            "delete" => delete_target(statement, at),
            "merge" => merge_target(statement, at),
            "truncate" => truncate_targets(statement, at),
            "copy" => match copy_target(statement, at) {
                Copy::From(name) => Some(vec![name]),
                Copy::Out => continue,
                Copy::Unread => None,
            },
            "alter" | "drop" | "create" if at == 0 => ddl_target(statement),
            _ => continue,
        };
        match target {
            Some(found) => found.into_iter().for_each(&mut push),
            None => return false,
        }
    }
    true
}

/// `INSERT [OR <conflict>] INTO <table>`.
fn insert_target(statement: &[Token<'_>], at: usize) -> Option<Vec<String>> {
    let mut next = at + 1;
    if statement.get(next)?.is("or") {
        next += 2;
    }
    if !statement.get(next)?.is("into") {
        return None;
    }
    name_at(statement, next + 1).map(|(name, _)| vec![name])
}

/// `UPDATE [OR <conflict>] [ONLY] <table>`.
fn update_target(statement: &[Token<'_>], at: usize) -> Option<Vec<String>> {
    let mut next = at + 1;
    if statement.get(next)?.is("or") {
        next += 2;
    }
    if statement.get(next)?.is("only") {
        next += 1;
    }
    // `UPDATE SET`, which names no table, is no `UPDATE` this reader can place.
    name_at(statement, next)
        .filter(|_| !statement[next].is("set"))
        .map(|(name, _)| vec![name])
}

/// `DELETE FROM [ONLY] <table>`.
/// The table of `MERGE INTO [ONLY] name`.
fn merge_target(statement: &[Token<'_>], at: usize) -> Option<Vec<String>> {
    if !statement.get(at + 1)?.is("into") {
        return None;
    }
    let mut next = at + 2;
    if statement.get(next)?.is("only") {
        next += 1;
    }
    name_at(statement, next).map(|(name, _)| vec![name])
}

fn delete_target(statement: &[Token<'_>], at: usize) -> Option<Vec<String>> {
    if !statement.get(at + 1)?.is("from") {
        return None;
    }
    let mut next = at + 2;
    if statement.get(next)?.is("only") {
        next += 1;
    }
    name_at(statement, next).map(|(name, _)| vec![name])
}

/// `TRUNCATE [TABLE] [ONLY] <table> [*] [, …]`.
fn truncate_targets(statement: &[Token<'_>], at: usize) -> Option<Vec<String>> {
    let mut next = at + 1;
    if statement.get(next)?.is("table") {
        next += 1;
    }
    let mut targets = Vec::new();
    loop {
        if statement.get(next)?.is("only") {
            next += 1;
        }
        let (name, after) = name_at(statement, next)?;
        targets.push(name);
        next = after;
        if statement.get(next) == Some(&Token::Punct('*')) {
            next += 1;
        }
        if statement.get(next) != Some(&Token::Punct(',')) {
            return Some(targets);
        }
        next += 1;
    }
}

/// What a `COPY` does.
enum Copy {
    /// `COPY <table> [(…)] FROM …`: it writes the table.
    From(String),
    /// `COPY <table> TO …`, `COPY (<query>) TO …`: it reads.
    Out,
    /// Anything else.
    Unread,
}

fn copy_target(statement: &[Token<'_>], at: usize) -> Copy {
    if statement.get(at + 1) == Some(&Token::Punct('(')) {
        return Copy::Out;
    }
    let Some((name, mut next)) = name_at(statement, at + 1) else {
        return Copy::Unread;
    };
    if statement.get(next) == Some(&Token::Punct('(')) {
        let Some(close) = statement[next..]
            .iter()
            .position(|token| *token == Token::Punct(')'))
        else {
            return Copy::Unread;
        };
        next += close + 1;
    }
    match statement.get(next) {
        Some(token) if token.is("from") => Copy::From(name),
        Some(token) if token.is("to") => Copy::Out,
        _ => Copy::Unread,
    }
}

/// The table a statement of DDL that begins it (`CREATE`, `ALTER`, `DROP`) is about:
/// none for an index, which holds no row of its own; `None` for anything else, which
/// may change what any table does.
fn ddl_target(statement: &[Token<'_>]) -> Option<Vec<String>> {
    const MODIFIERS: [&str; 6] = ["temp", "temporary", "unlogged", "global", "local", "unique"];
    let mut next = 1;
    while statement
        .get(next)
        .is_some_and(|token| MODIFIERS.iter().any(|modifier| token.is(modifier)))
    {
        next += 1;
    }
    let object = statement.get(next)?;
    if object.is("index") {
        return Some(Vec::new());
    }
    if !object.is("table") {
        return None;
    }
    next += 1;
    for word in ["if", "not", "exists", "only"] {
        if statement.get(next).is_some_and(|token| token.is(word)) {
            next += 1;
        }
    }
    let mut targets = Vec::new();
    loop {
        let (name, after) = name_at(statement, next)?;
        targets.push(name);
        if statement.get(after) != Some(&Token::Punct(',')) {
            return Some(targets);
        }
        next = after + 1;
    }
}

#[cfg(test)]
mod tests;
