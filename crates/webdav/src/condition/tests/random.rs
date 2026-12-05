//! Headers made from a seed, the same on every run: a failing case names its seed and
//! its text. Headers written as a client may write them read back as made; bytes at
//! random, and headers damaged a byte at a time, are refused or read, never a panic.

use std::fmt::Write as _;

use super::*;

/// The `SplitMix64` generator.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, bound: usize) -> usize {
        let bound = u64::try_from(bound).expect("a usize fits in u64");
        usize::try_from(self.next() % bound).expect("below a usize")
    }

    fn pick<'a>(&mut self, from: &[&'a str]) -> &'a str {
        from[self.below(from.len())]
    }
}

/// Linear whitespace, maybe none.
fn space(random: &mut Random) -> &'static str {
    ["", "", " ", "\t", "  ", " \t"][random.below(6)]
}

fn id(random: &mut Random) -> String {
    let (high, low) = (random.next() | 1, random.next());
    format!(
        "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
        high >> 32,
        (high >> 16) & 0xffff,
        high & 0xffff,
        low >> 48,
        low & 0xffff_ffff_ffff
    )
}

/// A state token as written between `<` and `>`, and as read.
fn state_token(random: &mut Random) -> (String, StateToken) {
    match random.below(4) {
        0 | 1 => {
            let id = id(random);
            let written = format!(
                "{}:{id}",
                random.pick(&["urn:uuid", "URN:UUID", "urn:UUID"])
            );
            (
                written,
                StateToken::Lock(LockToken::from_id(&id).expect("an id")),
            )
        }
        2 => {
            let uri = random
                .pick(&[
                    "DAV:no-lock",
                    "opaquelocktoken:f00",
                    "urn:x:%41;b",
                    "http://h/a?b",
                ])
                .to_owned();
            (uri.clone(), StateToken::Other(uri))
        }
        _ => {
            let uri = format!("urn:uuid:{}", id(random).to_uppercase());
            (uri.clone(), StateToken::Other(uri))
        }
    }
}

/// An entity tag as written between `[` and `]`, quoted pairs and all, and as read.
fn entity_tag(random: &mut Random) -> (String, EntityTag) {
    let (prefix, strength) = if random.below(3) == 0 {
        ("W/", Strength::Weak)
    } else {
        ("", Strength::Strong)
    };
    let mut written = format!("{prefix}\"");
    let mut opaque = String::new();
    for _ in 0..random.below(8) {
        let character = random.pick(&["a", "7", " ", "\t", "\"", "\\", "]", ")", "<", "N", "W/"]);
        if matches!(character, "\"" | "\\") || (character == "a" && random.below(4) == 0) {
            written.push('\\');
        }
        written.push_str(character);
        opaque.push_str(character);
    }
    written.push('"');
    (written, EntityTag::parsed(strength, opaque))
}

/// A header made at random: as a client writes it, and as it reads.
fn made(random: &mut Random) -> (String, IfHeader) {
    let tagged = random.below(2) == 0;
    let mut text = String::new();
    let mut lists = Vec::new();
    for _ in 0..=random.below(3) {
        let resource = tagged.then(|| {
            let tag = random.pick(&["/a", "/a/b%20c/", "/x?y=1", "http://h/d/", "urn:z"]);
            text.push_str(space(random));
            write!(text, "<{tag}>").expect("writing into a String");
            ResourceTag(tag.to_owned())
        });
        for _ in 0..=random.below(3) {
            text.push_str(space(random));
            text.push('(');
            let mut conditions = Vec::new();
            for _ in 0..=random.below(4) {
                text.push_str(space(random));
                let polarity = if random.below(3) == 0 {
                    text.push_str(random.pick(&["Not", "not", "NOT"]));
                    text.push_str(space(random));
                    Polarity::IsNot
                } else {
                    Polarity::Is
                };
                let checked = if random.below(2) == 0 {
                    let (written, token) = state_token(random);
                    write!(text, "<{written}>").expect("writing into a String");
                    Test::Token(token)
                } else {
                    let (written, tag) = entity_tag(random);
                    write!(text, "[{written}]").expect("writing into a String");
                    Test::Tag(tag)
                };
                conditions.push(Condition {
                    polarity,
                    test: checked,
                });
            }
            text.push_str(space(random));
            text.push(')');
            lists.push(List {
                resource: resource.clone(),
                conditions,
            });
        }
    }
    text.push_str(space(random));
    (text, IfHeader { lists })
}

/// What holds of every header that reads, whatever it was made from.
fn sound(header: &IfHeader, bytes: &[u8]) {
    let count: usize = header.lists.iter().map(|list| list.conditions.len()).sum();
    assert!(count <= MAX_CONDITIONS, "{bytes:?}");
    assert!(
        header.lists.iter().all(|list| !list.conditions.is_empty()),
        "{bytes:?}"
    );
    let tagged = header
        .lists
        .iter()
        .filter(|list| list.resource.is_some())
        .count();
    assert!(tagged == 0 || tagged == header.lists.len(), "{bytes:?}");
}

#[test]
fn headers_written_at_random_read_back_as_made() {
    for seed in 0..20_000 {
        let mut random = Random(seed);
        let (text, want) = made(&mut random);
        let got = IfHeader::try_from(text.as_bytes());
        assert_eq!(got.as_ref(), Ok(&want), "seed {seed}: {text:?}");
        sound(&want, text.as_bytes());
    }
}

#[test]
fn bytes_at_random_are_refused_or_read_without_a_panic() {
    const ALPHABET: &[u8] = b"()<>[]\" \t\\NotW/:urn:uid-0a\x00\xff,";
    let mut random = Random(7);
    for _ in 0..60_000 {
        let length = random.below(40);
        let bytes: Vec<u8> = (0..length)
            .map(|_| {
                if random.below(8) == 0 {
                    u8::try_from(random.below(256)).expect("a byte")
                } else {
                    ALPHABET[random.below(ALPHABET.len())]
                }
            })
            .collect();
        if let Ok(header) = IfHeader::try_from(bytes.as_slice()) {
            sound(&header, &bytes);
        }
    }
}

#[test]
fn headers_damaged_a_byte_at_a_time_are_refused_or_read_without_a_panic() {
    let mut random = Random(11);
    for seed in 0..20_000 {
        let (text, _) = made(&mut Random(seed));
        let mut bytes = text.into_bytes();
        let at = random.below(bytes.len() + 1);
        match random.below(3) {
            0 if at < bytes.len() => {
                bytes.remove(at);
            }
            1 => bytes.insert(at, b"()<>[]\"\\ N/"[random.below(11)]),
            _ => bytes.truncate(at),
        }
        if let Ok(header) = IfHeader::try_from(bytes.as_slice()) {
            sound(&header, &bytes);
        }
    }
}
