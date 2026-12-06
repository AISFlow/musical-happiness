//! The shared test vectors of `contracts/name-vectors.json`: the name each case is
//! shown by is the one the case says. Those of the name of a file
//! (`contracts/filename-vectors.json`) are in [`files`].

use std::path::Path;

use fvoci_model::PersonName;
use serde::Deserialize;

#[derive(Deserialize)]
struct Case {
    note: String,
    name: PersonName,
    shown: String,
}

#[derive(Deserialize)]
struct Vectors {
    cases: Vec<Case>,
}

#[test]
fn every_name_is_shown_as_the_vectors_say() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../contracts/name-vectors.json");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{} is read: {error}", path.display()));
    let vectors: Vectors = serde_json::from_str(&text).expect("the vectors are well formed");
    assert!(vectors.cases.len() > 10, "the vectors are found");
    for case in vectors.cases {
        assert_eq!(
            case.name.shown(),
            case.shown,
            "{}: {:?}",
            case.note,
            case.name
        );
    }
}

mod files {
    //! The shared test vectors of `contracts/filename-vectors.json`: for each name sent, the
    //! name the server keeps of it or why it is none, the projection of that name every
    //! system takes, and the name of a file written from it as a title. The web app's mirror
    //! (`apps/web/src/lib/save.ts`) is held to the same file.
    //!
    //! The names are made here, the same each time: a few written out, and the rest joined
    //! from pieces where names go wrong (blanks and dots at the end, Windows' devices and the
    //! characters it refuses, what shows nothing, controls, decomposed Hangul, long names).
    //! `FVOCI_REGRESSION_UPDATE=1` writes the file anew from the rules as they are.

    use std::fmt::Write as _;
    use std::path::PathBuf;

    use fvoci_model::{CleanFilename, UnfitFilename, is_portable_path};
    use serde::{Deserialize, Serialize};

    /// The vectors as the file holds them, its description aside.
    #[derive(Deserialize)]
    struct Vectors {
        cases: Vec<Case>,
    }

    /// What the vectors say of a name sent.
    #[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct Case {
        sent: String,
        /// The name kept (`CleanFilename::parse`), or null.
        name: Option<String>,
        /// Why it is none, or null.
        unfit: Option<String>,
        /// The projection of the name kept (`windows_safe`), or null.
        projected: Option<String>,
        /// The name of a file written from it as a title (`from_title`), or null.
        titled: Option<String>,
    }

    const DESCRIPTION: &str = "Shared test vectors of the name of a file: for each name sent, \
        the name the server keeps of it (CleanFilename::parse) or why it is none (too_long, \
        control, hidden, blank, dots), the projection of the name kept that every system takes \
        (windows_safe), and the name of a file written from it as a title (from_title). Made by \
        crates/model/tests/name_vectors.rs; FVOCI_REGRESSION_UPDATE=1 writes it anew.";

    /// Names written out: those a review found, and the edges of each rule.
    const WRITTEN: [&str; 24] = [
        "report.pdf",
        "report.",
        "notes ",
        "\u{3000}..",
        "\u{a0} .",
        "\u{2003}.",
        "...",
        ".",
        "..",
        "dir/",
        "C:\\fakepath\\a.txt",
        "NUL.pdf",
        "nul",
        "COM¹.txt",
        "COM10.txt",
        "Nul .tar",
        " CON.txt",
        "2026:12:05 회의?.pdf",
        "invoice\u{202e}fdp.exe",
        "a\u{200b}b.txt",
        "tab\there.txt",
        "\u{1F3F4}\u{E0067}\u{E0062}\u{E0073}\u{E0063}\u{E0074}\u{E007F}.png",
        "\u{2764}\u{FE0F}.txt",
        "\u{1112}\u{116C}\u{110B}\u{1174}\u{1105}\u{1169}\u{11A8}.hwp",
    ];

    /// The pieces the other names are joined from.
    const PIECES: [&str; 48] = [
        "a",
        "Report",
        "2026",
        "회의록",
        "\u{1112}\u{1161}\u{11AB}",
        "👍🏽",
        "家",
        "é",
        "e\u{301}",
        ".",
        "..",
        " ",
        "\u{a0}",
        "\u{2003}",
        "\u{3000}",
        "\u{202f}",
        ".pdf",
        ".tar.gz",
        ".hwp",
        ".abcdefghijklmnopq",
        "<",
        ">",
        ":",
        "\"",
        "/",
        "\\",
        "|",
        "?",
        "*",
        "CON",
        "nul",
        "Com1",
        "LPT³",
        "AUX.",
        "\t",
        "\u{85}",
        "\u{200b}",
        "\u{202e}",
        "\u{ad}",
        "\u{2060}",
        "\u{3164}",
        "\u{2800}",
        "\u{feff}",
        "\u{e0067}",
        "\u{1bca0}",
        "\u{fe0f}",
        "\u{e0100}",
        "\u{17b4}",
    ];

    /// A long piece, of which a name holds one at most, and how many times: near the most
    /// bytes a name keeps, so that the pieces around it make it longer.
    const LONG: [(&str, usize); 3] = [("a", 240), ("가", 82), ("👍🏽", 30)];

    /// How many names are joined from pieces.
    const JOINED: usize = 1000;

    /// A generator of numbers, the same from the same seed (`SplitMix64`).
    struct Numbers(u64);

    impl Numbers {
        fn below(&mut self, bound: usize) -> usize {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^= z >> 31;
            usize::try_from(z % u64::try_from(bound).expect("a bound")).expect("an index")
        }
    }

    /// The names of the vectors: [`WRITTEN`] and one longer than a name sent may be, then
    /// [`JOINED`] joined from 1 to 6 pieces, one in twelve with a long piece before or after
    /// them.
    fn names() -> Vec<String> {
        let mut numbers = Numbers(0x5EED_F11E);
        let mut names: Vec<String> = WRITTEN.iter().map(|&name| name.to_owned()).collect();
        names.push(format!("{}.pdf", "x".repeat(4093)));
        for _ in 0..JOINED {
            let mut name = String::new();
            for _ in 0..=numbers.below(6) {
                name.push_str(PIECES[numbers.below(PIECES.len())]);
            }
            if numbers.below(12) == 0 {
                let (piece, times) = LONG[numbers.below(LONG.len())];
                name.insert_str(numbers.below(2) * name.len(), &piece.repeat(times));
            }
            names.push(name);
        }
        names
    }

    fn unfit_code(unfit: UnfitFilename) -> &'static str {
        match unfit {
            UnfitFilename::TooLong => "too_long",
            UnfitFilename::Control => "control",
            UnfitFilename::Hidden => "hidden",
            UnfitFilename::Blank => "blank",
            UnfitFilename::Dots => "dots",
        }
    }

    /// What the rules say of `sent`, after checking what holds of every name: a name kept or
    /// written from a title reads back as itself, and the projection of a name kept is a
    /// name, its own projection, and portable.
    fn case_of(sent: String) -> Case {
        let titled = CleanFilename::from_title(&sent).map(CleanFilename::into_string);
        if let Some(titled) = &titled {
            let read = CleanFilename::parse(titled).map(CleanFilename::into_string);
            assert_eq!(read.as_ref(), Ok(titled), "{sent:?}: written from a title");
        }
        match CleanFilename::parse(&sent) {
            Ok(name) => {
                assert_eq!(
                    CleanFilename::parse(name.as_str()).as_ref(),
                    Ok(&name),
                    "{sent:?}"
                );
                let projected = name.windows_safe();
                assert_eq!(
                    CleanFilename::parse(projected.as_str()).as_ref(),
                    Ok(&projected),
                    "{sent:?}: the projection {projected:?} is a name"
                );
                assert_eq!(
                    projected.windows_safe(),
                    projected,
                    "{sent:?}: its own projection"
                );
                assert!(
                    is_portable_path(projected.as_str()),
                    "{sent:?}: {projected:?}"
                );
                Case {
                    sent,
                    name: Some(name.into_string()),
                    unfit: None,
                    projected: Some(projected.into_string()),
                    titled,
                }
            }
            Err(unfit) => Case {
                sent,
                name: None,
                unfit: Some(unfit_code(unfit).to_owned()),
                projected: None,
                titled,
            },
        }
    }

    /// The vectors as the file holds them: one case a line, every character outside ASCII
    /// written as its `\u` escape, so that none hides in the file.
    fn written(cases: &[Case]) -> String {
        let mut text = String::from("{\n  \"description\": ");
        text.push_str(&serde_json::to_string(DESCRIPTION).expect("the description"));
        text.push_str(",\n  \"cases\": [\n");
        for (index, case) in cases.iter().enumerate() {
            let line = serde_json::to_string(case).expect("a case");
            let comma = if index + 1 < cases.len() { "," } else { "" };
            text.push_str("    ");
            for unit in line.chars() {
                if unit.is_ascii() {
                    text.push(unit);
                } else {
                    for half in unit.encode_utf16(&mut [0; 2]) {
                        write!(text, "\\u{half:04x}").expect("written");
                    }
                }
            }
            text.push_str(comma);
            text.push('\n');
        }
        text.push_str("  ]\n}\n");
        text
    }

    #[test]
    fn every_name_is_read_and_projected_as_the_vectors_say() {
        let cases: Vec<Case> = names().into_iter().map(case_of).collect();
        assert!(
            cases.iter().any(|case| case.unfit.is_some()),
            "some are refused"
        );
        assert!(
            cases.iter().any(|case| case.name != case.projected),
            "some are projected"
        );
        let path =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../contracts/filename-vectors.json");
        let actual = written(&cases);
        if std::env::var("FVOCI_REGRESSION_UPDATE").as_deref() == Ok("1") {
            assert!(std::env::var_os("CI").is_none(), "no recording under CI");
            std::fs::write(&path, &actual).expect("the vectors are written");
            return;
        }
        let pinned = std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("{} is read: {error}", path.display()));
        let vectors: Vectors = serde_json::from_str(&pinned).expect("the vectors are well formed");
        for (want, got) in vectors.cases.iter().zip(&cases) {
            assert_eq!(want, got, "the vectors hold another verdict");
        }
        assert_eq!(
            vectors.cases.len(),
            cases.len(),
            "the vectors hold every name"
        );
        assert_eq!(pinned, actual, "the vectors are written as they are made");
    }
}
