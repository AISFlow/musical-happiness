//! Hangul in Latin letters for generated citation keys: the Revised Romanization of each
//! syllable, and the spelling Koreans write their family names in (`김` as `kim`, `이`
//! as `lee`), which the Revised Romanization does not give.

/// Initial consonants, in Unicode's order.
const INITIALS: [&str; 19] = [
    "g", "kk", "n", "d", "tt", "r", "m", "b", "pp", "s", "ss", "", "j", "jj", "ch", "k", "t", "p",
    "h",
];

/// Vowels, in Unicode's order.
const VOWELS: [&str; 21] = [
    "a", "ae", "ya", "yae", "eo", "e", "yeo", "ye", "o", "wa", "wae", "oe", "yo", "u", "wo", "we",
    "wi", "yu", "eu", "ui", "i",
];

/// Final consonants, in Unicode's order, as they sound at the end of a syllable.
const FINALS: [&str; 28] = [
    "", "k", "k", "k", "n", "n", "n", "t", "l", "k", "m", "l", "l", "l", "p", "l", "m", "p", "p",
    "t", "t", "ng", "t", "t", "k", "t", "p", "t",
];

/// Family names as their bearers write them, where that differs from the Revised
/// Romanization.
const SURNAMES: &[(&str, &str)] = &[
    ("김", "kim"),
    ("이", "lee"),
    ("박", "park"),
    ("최", "choi"),
    ("정", "jung"),
    ("강", "kang"),
    ("조", "cho"),
    ("윤", "yoon"),
    ("장", "jang"),
    ("임", "lim"),
    ("한", "han"),
    ("오", "oh"),
    ("서", "seo"),
    ("신", "shin"),
    ("권", "kwon"),
    ("황", "hwang"),
    ("안", "ahn"),
    ("송", "song"),
    ("류", "ryu"),
    ("유", "yoo"),
    ("전", "jeon"),
    ("홍", "hong"),
    ("고", "ko"),
    ("문", "moon"),
    ("양", "yang"),
    ("손", "son"),
    ("배", "bae"),
    ("백", "baek"),
    ("허", "heo"),
    ("남", "nam"),
    ("심", "shim"),
    ("노", "noh"),
    ("하", "ha"),
    ("곽", "kwak"),
    ("성", "sung"),
    ("차", "cha"),
    ("주", "joo"),
    ("우", "woo"),
    ("구", "koo"),
    ("민", "min"),
    ("진", "jin"),
    ("나", "na"),
    ("지", "ji"),
    ("엄", "eom"),
    ("채", "chae"),
    ("원", "won"),
    ("천", "cheon"),
    ("방", "bang"),
    ("공", "kong"),
    ("현", "hyun"),
    ("함", "ham"),
    ("변", "byun"),
    ("염", "yeom"),
    ("여", "yeo"),
    ("추", "choo"),
    ("도", "do"),
    ("소", "so"),
    ("석", "seok"),
    ("선", "sun"),
    ("설", "seol"),
    ("마", "ma"),
    ("길", "gil"),
    ("연", "yeon"),
    ("위", "wi"),
    ("표", "pyo"),
    ("명", "myung"),
    ("기", "ki"),
    ("반", "ban"),
    ("왕", "wang"),
    ("금", "keum"),
    ("옥", "ok"),
    ("육", "yook"),
    ("인", "in"),
    ("맹", "maeng"),
    ("제", "je"),
    ("모", "mo"),
    ("탁", "tak"),
    ("국", "kook"),
    ("어", "eo"),
    ("은", "eun"),
    ("편", "pyeon"),
    ("용", "yong"),
    ("남궁", "namgoong"),
    ("황보", "hwangbo"),
    ("제갈", "jegal"),
    ("선우", "sunwoo"),
    ("독고", "dokgo"),
    ("사공", "sagong"),
];

/// `name`, a family name: as its bearers write it when it is a common one, else as
/// [`syllables`] writes it.
pub(super) fn surname(name: &str) -> String {
    SURNAMES
        .iter()
        .find(|(hangul, _)| *hangul == name)
        .map_or_else(|| syllables(name), |(_, latin)| (*latin).to_owned())
}

/// `text` with every precomposed Hangul syllable in the Revised Romanization, syllable
/// by syllable, and everything else as it is.
pub(super) fn syllables(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        let Some(index) = u32::from(ch).checked_sub(0xAC00).filter(|i| *i < 11_172) else {
            out.push(ch);
            continue;
        };
        let at = |i: u32| usize::try_from(i).unwrap_or(0);
        out.push_str(INITIALS[at(index / 588)]);
        out.push_str(VOWELS[at(index % 588 / 28)]);
        out.push_str(FINALS[at(index % 28)]);
    }
    out
}
