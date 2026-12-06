use super::*;
use crate::{Block, BlockError, BlockType};

/// The decomposed (NFD) Korean of a name, as macOS sends it.
fn decomposed(name: &str) -> String {
    name.nfd().collect()
}

fn parsed(sent: &str) -> String {
    CleanFilename::parse(sent)
        .unwrap_or_else(|unfit| panic!("{sent:?} {unfit}"))
        .into_string()
}

fn safe(sent: &str) -> String {
    CleanFilename::parse(sent)
        .unwrap_or_else(|unfit| panic!("{sent:?} {unfit}"))
        .windows_safe()
        .into_string()
}

#[test]
fn a_name_is_its_last_segment_in_nfc() {
    for (sent, kept) in [
        ("a.txt", "a.txt"),
        ("dir/a.txt", "a.txt"),
        (r"C:\fakepath\보고서.pdf", "보고서.pdf"),
        (r"c:\dir/x.png", "x.png"),
        ("../../etc/passwd", "passwd"),
        ("../a", "a"),
        ("...", "..."),
        (".hidden", ".hidden"),
        ("a.", "a."),
        (" a ", " a "),
        ("Q#3 at 100%.pdf", "Q#3 at 100%.pdf"),
        ("2026:12:05 회의?.pdf", "2026:12:05 회의?.pdf"),
    ] {
        assert_eq!(parsed(sent), kept, "{sent:?}");
    }
    let nfd = decomposed("한글 보고서: 2026?.pdf");
    assert_ne!(nfd, "한글 보고서: 2026?.pdf", "the fixture is decomposed");
    assert_eq!(parsed(&nfd), "한글 보고서: 2026?.pdf", "composed");
    assert_eq!(
        parsed(&decomposed("이력서_최종(1).hwp")),
        "이력서_최종(1).hwp"
    );
}

#[test]
fn a_name_that_is_none_says_why() {
    let longer = "a".repeat(MAX_SENT_FILENAME_BYTES + 1);
    for (sent, why) in [
        ("", UnfitFilename::Blank),
        (" ", UnfitFilename::Blank),
        ("\u{3000}", UnfitFilename::Blank),
        ("dir/", UnfitFilename::Blank),
        (r"dir\", UnfitFilename::Blank),
        (r"a/b\ ", UnfitFilename::Blank),
        (".", UnfitFilename::Dots),
        ("..", UnfitFilename::Dots),
        ("dir/..", UnfitFilename::Dots),
        (r"dir\.", UnfitFilename::Dots),
        ("a\0.txt", UnfitFilename::Control),
        ("a\n.txt", UnfitFilename::Control),
        ("a\x07.txt", UnfitFilename::Control),
        ("a\x7f.txt", UnfitFilename::Control),
        ("a\u{85}.txt", UnfitFilename::Control),
        ("dir\t/a.txt", UnfitFilename::Control),
        ("invoice\u{202E}fdp.exe", UnfitFilename::Hidden),
        ("doc\u{202A}x.txt", UnfitFilename::Hidden),
        ("doc\u{2066}x.txt", UnfitFilename::Hidden),
        ("doc\u{2069}x.txt", UnfitFilename::Hidden),
        ("doc\u{200B}x.txt", UnfitFilename::Hidden),
        ("doc\u{200F}x.txt", UnfitFilename::Hidden),
        ("doc\u{061C}x.txt", UnfitFilename::Hidden),
        ("doc\u{00AD}x.txt", UnfitFilename::Hidden),
        ("doc\u{2028}x.txt", UnfitFilename::Hidden),
        ("\u{FEFF}a.txt", UnfitFilename::Hidden),
        ("a\u{E0041}.txt", UnfitFilename::Hidden),
        (longer.as_str(), UnfitFilename::TooLong),
    ] {
        assert_eq!(CleanFilename::parse(sent), Err(why), "{sent:?}");
    }
    assert_eq!(
        UnfitFilename::Hidden.reason(),
        RefusalReason::InvalidCharacters
    );
    assert_eq!(UnfitFilename::Blank.reason(), RefusalReason::Required);
}

#[test]
fn a_long_name_is_cut_between_graphemes_before_its_extension() {
    // 100 syllables, 300 bytes in NFC and 3 code points each in NFD.
    let long = format!("{}.hwp", "가".repeat(100));
    let cut = parsed(&decomposed(&long));
    assert!(cut.len() <= MAX_FILENAME_BYTES, "{}", cut.len());
    assert_eq!(cut, format!("{}.hwp", "가".repeat(83)), "whole syllables");
    // A flag is one grapheme of two characters: it is never parted.
    let flags = format!("{}.txt", "🇰🇷".repeat(40));
    let cut = parsed(&flags);
    let stem = cut.strip_suffix(".txt").expect("the extension is kept");
    assert_eq!(stem, "🇰🇷".repeat(31), "whole flags");
    // An extension longer than one kept, or with more than letters and digits, is cut
    // with the rest.
    let odd = format!("{}.tar-gz", "a".repeat(300));
    assert_eq!(parsed(&odd), "a".repeat(MAX_FILENAME_BYTES));
    let one_grapheme = format!("a{}", "\u{301}".repeat(200));
    let cut = parsed(&one_grapheme);
    assert!(
        !cut.is_empty() && cut.len() <= MAX_FILENAME_BYTES,
        "a grapheme longer than the room is cut between its characters"
    );
    let blanks = format!("{}x", " ".repeat(300));
    assert_eq!(
        CleanFilename::parse(&blanks),
        Err(UnfitFilename::Blank),
        "what is kept of it is blank"
    );
}

#[test]
fn a_clean_name_reads_back_as_itself() {
    let long = format!("{}.hwp", "가".repeat(100));
    for sent in [
        decomposed("한글 보고서: 2026?.pdf"),
        decomposed("이력서_최종(1).hwp"),
        "NUL.pdf".to_owned(),
        r"C:\fakepath\a.txt".to_owned(),
        decomposed(&long),
        "...".to_owned(),
        "\u{3000}..".to_owned(),
        "\u{a0} .".to_owned(),
    ] {
        let once = CleanFilename::parse(&sent).expect("a name");
        let twice = CleanFilename::parse(once.as_str()).expect("still a name");
        assert_eq!(once, twice, "{sent:?}");
        let safe = once.windows_safe();
        assert_eq!(safe.windows_safe(), safe, "{sent:?}: its own projection");
        assert!(safe.is_windows_safe(), "{sent:?}");
        assert_eq!(
            CleanFilename::parse(safe.as_str()).as_ref(),
            Ok(&safe),
            "{sent:?}: the projection is a clean name"
        );
    }
}

#[test]
fn the_windows_projection_is_a_name_windows_takes() {
    for (sent, projected) in [
        ("2026:12:05 회의?.pdf", "2026_12_05 회의_.pdf"),
        ("한글 보고서: 2026?.pdf", "한글 보고서_ 2026_.pdf"),
        ("이력서_최종(1).hwp", "이력서_최종(1).hwp"),
        ("<a>|\"b\"*.txt", "_a___b__.txt"),
        ("NUL.pdf", "_NUL.pdf"),
        ("nul", "_nul"),
        ("CON.notes.md", "_CON.notes.md"),
        ("Nul .tar", "_Nul .tar"),
        ("com1.txt", "_com1.txt"),
        ("LPT9", "_LPT9"),
        ("COM¹.txt", "_COM¹.txt"),
        ("COM10.txt", "COM10.txt"),
        ("Console.pdf", "Console.pdf"),
        (" CON.txt", " CON.txt"),
        ("a. . ", "a"),
        ("report.pdf.", "report.pdf"),
        ("...", "_"),
        ("\u{3000}..", "_"),
        ("\u{a0} .", "_"),
        ("\u{2003}.", "_"),
        ("Q#3 at 100%.pdf", "Q#3 at 100%.pdf"),
    ] {
        assert_eq!(safe(sent), projected, "{sent:?}");
    }
    // A device's name at the longest a name is: the `_` before it does not make it longer.
    let long_device = format!("NUL.{}", "a".repeat(MAX_FILENAME_BYTES - 4));
    let projected = safe(&long_device);
    assert!(projected.starts_with("_NUL."), "{projected}");
    assert_eq!(projected.len(), MAX_FILENAME_BYTES);
}

#[test]
fn a_title_is_one_segment_of_what_shows() {
    let title = |text: &str| CleanFilename::from_title(text).map(CleanFilename::into_string);
    assert_eq!(
        title("Plan / Q3: draft?").as_deref(),
        Some("Plan _ Q3: draft?")
    );
    assert_eq!(
        title("../../etc/passwd").as_deref(),
        Some(".._.._etc_passwd")
    );
    assert_eq!(title(".."), None);
    assert_eq!(title(""), None);
    assert_eq!(title("\u{200B}"), None, "nothing of it shows");
    assert_eq!(title("  \u{202E}gpj.exe  ").as_deref(), Some("  gpj.exe  "));
    assert_eq!(title("tab\tand\u{0}null").as_deref(), Some("tab_and_null"));
    assert_eq!(title("one\u{2028}two\u{2029}").as_deref(), Some("one two "));
    assert_eq!(
        title("\u{1100}\u{200B}\u{1161}").as_deref(),
        Some("가"),
        "letters an invisible character parted compose once it goes"
    );
    assert_eq!(
        title("e\u{200D}\u{0301}").as_deref(),
        Some("\u{00E9}"),
        "a mark a joiner parted composes with its letter"
    );
    let long = title(&"가".repeat(200)).expect("a name");
    assert_eq!(long.len(), 85 * 3, "cut as a name is");
}

#[test]
fn a_portable_path_is_of_names_every_system_takes() {
    for path in [
        "version.json",
        "01890000-0000-7000-8000-000000000001/container.jsonl",
        "Names/files/한글 보고서_ 2026_.pdf",
        "Names/files/_NUL.pdf",
        "Names/회의.md",
    ] {
        assert!(is_portable_path(path), "{path:?}");
    }
    let decomposed = decomposed("Names/회의.md");
    for path in [
        "Names/files/한글 보고서: 2026?.pdf",
        "Names/files/NUL.pdf",
        decomposed.as_str(),
        "Names//a.md",
        "Names/../a.md",
        "Names/a.md/",
        "Names\\a.md",
        "Names/a. ",
        "",
    ] {
        assert!(!is_portable_path(path), "{path:?}");
    }
}

/// An attachment is called by its file's name, as a file's name is kept: one segment,
/// composed, cut, without what hides or turns it. No write gives it another.
#[test]
fn an_attachment_is_called_by_the_name_of_a_file() {
    let attachment = |title: &str| Block {
        container_id: "board".to_owned(),
        block_type: BlockType::Attachment,
        title: title.to_owned(),
        ..Block::default()
    };
    for title in ["", "report.pdf", "회의록.hwp", "\u{2764}\u{FE0F}.txt"] {
        assert_eq!(attachment(title).validate(), Ok(()), "{title:?}");
    }
    let long = format!("{}.pdf", "a".repeat(300));
    for title in [
        "invoice\u{202E}fdp.exe",
        "a\u{200B}b.pdf",
        "../../etc/x.pdf",
        "C:\\fakepath\\y.pdf",
        "\u{1112}\u{1161}\u{11AB}.pdf",
        &long,
        "..",
        " ",
    ] {
        assert_eq!(
            attachment(title).validate(),
            Err(BlockError::AttachmentTitleNotAName),
            "{title:?}"
        );
    }
}
