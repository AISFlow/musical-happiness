//! The tree of a formula, read from its words by recursive descent that stops at
//! [`FORMULA_MAX_DEPTH`] levels and [`FORMULA_MAX_NODES`] nodes.
//!
//! A chain of one operator (`a + b - c`, `a * b / c`, `a and b and c`) is one node with
//! every operand, so that a long sum is wide, not deep: the depth is that of the
//! parentheses and the calls written.

use super::lex::{Spanned, Token};
use super::{FORMULA_MAX_DEPTH, FORMULA_MAX_NODES, FormulaError, FormulaErrorKind, Function};

/// How two operands of a sum are joined.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Sign {
    Plus,
    Minus,
}

/// How two operands of a product are joined.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Times {
    Multiply,
    Divide,
    Remainder,
}

/// A comparison of two operands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Compare {
    Equal,
    NotEqual,
    Less,
    LessOrEqual,
    Greater,
    GreaterOrEqual,
}

impl Compare {
    /// Whether it asks for an order, which a boolean has not.
    pub(super) const fn orders(self) -> bool {
        !matches!(self, Self::Equal | Self::NotEqual)
    }
}

/// A node of the tree, with the character it starts at.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Node {
    pub(super) kind: NodeKind,
    pub(super) at: usize,
}

/// What a node is.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum NodeKind {
    Number(f64),
    Text(String),
    Bool(bool),
    /// `prop("Name")`: the property named so, by its place among the formula's references.
    Property(usize),
    Negate(Box<Node>),
    Not(Box<Node>),
    /// The first operand, then each other with how it is joined.
    Sum(Box<Node>, Vec<(Sign, Node)>),
    Product(Box<Node>, Vec<(Times, Node)>),
    Compare(Compare, Box<Node>, Box<Node>),
    And(Vec<Node>),
    Or(Vec<Node>),
    Call(Function, Vec<Node>),
}

/// What reading a formula gives: its tree, and the names its `prop(…)` calls give, each
/// once, in the order they are first written.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Parsed {
    pub(super) root: Node,
    pub(super) references: Vec<String>,
}

/// Reads the words of a formula into its tree.
///
/// # Errors
///
/// Returns [`FormulaErrorKind::Syntax`] where the words make no formula,
/// [`FormulaErrorKind::TooDeep`] and [`FormulaErrorKind::TooManyNodes`] past the caps,
/// [`FormulaErrorKind::UnknownFunction`] and [`FormulaErrorKind::Arity`] for a call no
/// function answers.
pub(super) fn parse(tokens: &[Spanned], length: usize) -> Result<Parsed, FormulaError> {
    let mut reader = Reader {
        tokens,
        next: 0,
        nodes: 0,
        references: Vec::new(),
        length,
    };
    let root = reader.or(0)?;
    if let Some(extra) = reader.peek() {
        return Err(FormulaError::at(
            FormulaErrorKind::Syntax,
            extra.at,
            "the formula goes on after its end",
        ));
    }
    Ok(Parsed {
        root,
        references: reader.references,
    })
}

struct Reader<'t> {
    tokens: &'t [Spanned],
    next: usize,
    nodes: usize,
    references: Vec<String>,
    /// The characters of the formula, where an error at its end is.
    length: usize,
}

impl Reader<'_> {
    fn peek(&self) -> Option<&Spanned> {
        self.tokens.get(self.next)
    }

    fn here(&self) -> usize {
        self.peek().map_or(self.length, |token| token.at)
    }

    /// Takes the next word if `pick` says what it is.
    fn take<T>(&mut self, pick: impl Fn(&Token) -> Option<T>) -> Option<(T, usize)> {
        let spanned = self.peek()?;
        let picked = pick(&spanned.token)?;
        let at = spanned.at;
        self.next += 1;
        Some((picked, at))
    }

    fn expect(&mut self, wanted: &Token, what: &str) -> Result<(), FormulaError> {
        match self.peek() {
            Some(spanned) if spanned.token == *wanted => {
                self.next += 1;
                Ok(())
            }
            _ => Err(FormulaError::at(
                FormulaErrorKind::Syntax,
                self.here(),
                format!("{what} is expected here"),
            )),
        }
    }

    fn node(&mut self, kind: NodeKind, at: usize) -> Result<Node, FormulaError> {
        self.nodes += 1;
        if self.nodes > FORMULA_MAX_NODES {
            return Err(FormulaError::at(
                FormulaErrorKind::TooManyNodes,
                at,
                format!("a formula has at most {FORMULA_MAX_NODES} parts"),
            ));
        }
        Ok(Node { kind, at })
    }

    fn deeper(&self, depth: usize) -> Result<usize, FormulaError> {
        if depth >= FORMULA_MAX_DEPTH {
            return Err(FormulaError::at(
                FormulaErrorKind::TooDeep,
                self.here(),
                format!("a formula nests at most {FORMULA_MAX_DEPTH} levels"),
            ));
        }
        Ok(depth + 1)
    }

    fn or(&mut self, depth: usize) -> Result<Node, FormulaError> {
        let depth = self.deeper(depth)?;
        let at = self.here();
        let first = self.and(depth)?;
        let mut operands = vec![first];
        while self
            .take(|token| is_word(token, "or", &Token::OrMark))
            .is_some()
        {
            operands.push(self.and(depth)?);
        }
        if operands.len() == 1 {
            return Ok(operands.remove(0));
        }
        self.node(NodeKind::Or(operands), at)
    }

    fn and(&mut self, depth: usize) -> Result<Node, FormulaError> {
        let at = self.here();
        let first = self.not(depth)?;
        let mut operands = vec![first];
        while self
            .take(|token| is_word(token, "and", &Token::AndMark))
            .is_some()
        {
            operands.push(self.not(depth)?);
        }
        if operands.len() == 1 {
            return Ok(operands.remove(0));
        }
        self.node(NodeKind::And(operands), at)
    }

    fn not(&mut self, depth: usize) -> Result<Node, FormulaError> {
        if let Some(((), at)) = self.take(|token| is_word(token, "not", &Token::NotMark)) {
            let depth = self.deeper(depth)?;
            let operand = self.not(depth)?;
            return self.node(NodeKind::Not(Box::new(operand)), at);
        }
        self.compare(depth)
    }

    fn compare(&mut self, depth: usize) -> Result<Node, FormulaError> {
        let left = self.sum(depth)?;
        let Some((operator, at)) = self.take(comparison) else {
            return Ok(left);
        };
        let right = self.sum(depth)?;
        if let Some(again) = self.peek().filter(|next| comparison(&next.token).is_some()) {
            return Err(FormulaError::at(
                FormulaErrorKind::Syntax,
                again.at,
                "comparisons are not chained: join them with and",
            ));
        }
        self.node(
            NodeKind::Compare(operator, Box::new(left), Box::new(right)),
            at,
        )
    }

    fn sum(&mut self, depth: usize) -> Result<Node, FormulaError> {
        let at = self.here();
        let first = self.product(depth)?;
        let mut rest = Vec::new();
        while let Some((sign, _)) = self.take(|token| match token {
            Token::Plus => Some(Sign::Plus),
            Token::Minus => Some(Sign::Minus),
            _ => None,
        }) {
            rest.push((sign, self.product(depth)?));
        }
        if rest.is_empty() {
            return Ok(first);
        }
        self.node(NodeKind::Sum(Box::new(first), rest), at)
    }

    fn product(&mut self, depth: usize) -> Result<Node, FormulaError> {
        let at = self.here();
        let first = self.unary(depth)?;
        let mut rest = Vec::new();
        while let Some((times, _)) = self.take(|token| match token {
            Token::Star => Some(Times::Multiply),
            Token::Slash => Some(Times::Divide),
            Token::Percent => Some(Times::Remainder),
            _ => None,
        }) {
            rest.push((times, self.unary(depth)?));
        }
        if rest.is_empty() {
            return Ok(first);
        }
        self.node(NodeKind::Product(Box::new(first), rest), at)
    }

    fn unary(&mut self, depth: usize) -> Result<Node, FormulaError> {
        if let Some(((), at)) = self.take(|token| (*token == Token::Minus).then_some(())) {
            let depth = self.deeper(depth)?;
            let operand = self.unary(depth)?;
            return self.node(NodeKind::Negate(Box::new(operand)), at);
        }
        self.primary(depth)
    }

    fn primary(&mut self, depth: usize) -> Result<Node, FormulaError> {
        let at = self.here();
        let Some(spanned) = self.peek().cloned() else {
            return Err(FormulaError::at(
                FormulaErrorKind::Syntax,
                at,
                "the formula ends where a value is expected",
            ));
        };
        self.next += 1;
        match spanned.token {
            Token::Number(number) => self.node(NodeKind::Number(number), at),
            Token::Text(text) => self.node(NodeKind::Text(text), at),
            Token::Open => {
                let inner = self.or(depth)?;
                self.expect(&Token::Close, "a closing parenthesis")?;
                Ok(inner)
            }
            Token::Name(name) => self.named(&name, at, depth),
            _ => Err(FormulaError::at(
                FormulaErrorKind::Syntax,
                at,
                "a value is expected here",
            )),
        }
    }

    fn named(&mut self, name: &str, at: usize, depth: usize) -> Result<Node, FormulaError> {
        match name {
            "true" => return self.node(NodeKind::Bool(true), at),
            "false" => return self.node(NodeKind::Bool(false), at),
            _ => {}
        }
        if name == "prop" {
            self.expect(&Token::Open, "an opening parenthesis")?;
            let Some((referred, _)) = self.take(|token| match token {
                Token::Text(text) => Some(text.clone()),
                _ => None,
            }) else {
                return Err(FormulaError::at(
                    FormulaErrorKind::Syntax,
                    self.here(),
                    "prop takes the name of a property in double quotes",
                ));
            };
            self.expect(&Token::Close, "a closing parenthesis")?;
            let index =
                if let Some(index) = self.references.iter().position(|seen| *seen == referred) {
                    index
                } else {
                    self.references.push(referred);
                    self.references.len() - 1
                };
            return self.node(NodeKind::Property(index), at);
        }
        let Some(function) = Function::named(name) else {
            return Err(FormulaError::at(
                FormulaErrorKind::UnknownFunction,
                at,
                format!("there is no function {name}"),
            ));
        };
        self.expect(&Token::Open, "an opening parenthesis")?;
        let mut arguments = Vec::new();
        if self
            .take(|token| (*token == Token::Close).then_some(()))
            .is_none()
        {
            loop {
                arguments.push(self.or(depth)?);
                if self
                    .take(|token| (*token == Token::Comma).then_some(()))
                    .is_some()
                {
                    continue;
                }
                self.expect(&Token::Close, "a comma or a closing parenthesis")?;
                break;
            }
        }
        if !function.takes(arguments.len()) {
            return Err(FormulaError::at(
                FormulaErrorKind::Arity,
                at,
                format!("{name} takes {}", function.arity_words()),
            ));
        }
        self.node(NodeKind::Call(function, arguments), at)
    }
}

/// Whether the token is the word `word` or its mark.
fn is_word(token: &Token, word: &str, mark: &Token) -> Option<()> {
    let named = matches!(token, Token::Name(name) if name == word);
    (named || token == mark).then_some(())
}

fn comparison(token: &Token) -> Option<Compare> {
    Some(match token {
        Token::Equal => Compare::Equal,
        Token::NotEqual => Compare::NotEqual,
        Token::Less => Compare::Less,
        Token::LessOrEqual => Compare::LessOrEqual,
        Token::Greater => Compare::Greater,
        Token::GreaterOrEqual => Compare::GreaterOrEqual,
        _ => return None,
    })
}
