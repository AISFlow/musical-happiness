use super::*;

fn basic() -> NoteType {
    NoteType {
        cloze: false,
        fields: vec!["Front".into(), "Back".into(), "Extra".into()],
        templates: vec![
            (
                "{{Front}}".into(),
                "{{FrontSide}}<hr id=answer>{{Back}}<br>{{#Extra}}{{Extra}}{{/Extra}}".into(),
            ),
            ("{{Back}}".into(), "{{FrontSide}}<hr>{{Front}}".into()),
        ],
    }
}

#[test]
fn a_template_names_its_fields_and_a_reversed_card_swaps_the_sides() {
    assert_eq!(
        field_names(
            "{{#A}}{{text:A}}{{/A}} {{FrontSide}} {{ B }} {{!c}}",
            TypedAnswer::Shown
        ),
        ["A", "B"]
    );
    let fields = note_sides(&["犬", "dog", ""], 100, 33);
    let (front, back) = card_sides(&basic(), &fields, 0);
    assert_eq!((front.text.as_str(), back.text.as_str()), ("犬", "dog"));
    let (front, back) = card_sides(&basic(), &fields, 1);
    assert_eq!((front.text.as_str(), back.text.as_str()), ("dog", "犬"));
}

#[test]
fn a_cloze_card_keeps_its_deletions_in_the_text() {
    let cloze = NoteType {
        cloze: true,
        fields: vec!["Text".into(), "Back Extra".into()],
        templates: vec![(
            "{{cloze:Text}}".into(),
            "{{cloze:Text}}<br>{{Back Extra}}".into(),
        )],
    };
    let fields = note_sides(
        &[
            "{{c1::Seoul}} is the capital of {{c2::Korea::country}}",
            "Asia",
        ],
        100,
        33,
    );
    let (front, back) = card_sides(&cloze, &fields, 1);
    assert_eq!(
        front.text,
        "{{c1::Seoul}} is the capital of {{c2::Korea::country}}"
    );
    assert_eq!(back.text, "Asia");
}

#[test]
fn a_typed_answer_is_the_backs_and_shows_nothing_on_the_question() {
    let typed = NoteType {
        cloze: false,
        fields: vec!["Front".into(), "Back".into()],
        templates: vec![(
            "{{Front}}\n\n{{type:Back}}".into(),
            "{{Front}}\n\n<hr id=answer>\n\n{{type:Back}}".into(),
        )],
    };
    let fields = note_sides(&["犬", "dog"], 100, 33);
    let (front, back) = card_sides(&typed, &fields, 0);
    assert_eq!((front.text.as_str(), back.text.as_str()), ("犬", "dog"));
    assert_eq!(
        field_names("{{type:cloze:Text}}{{cloze:Text}}", TypedAnswer::Hidden),
        ["Text"]
    );
}

#[test]
fn a_field_without_its_ends_reads_in_linear_time() {
    // Quadratic, either would take a minute or more; linear, well under a second.
    for field in ["&".repeat(1 << 20), "[sound:".repeat(300_000)] {
        let started = std::time::Instant::now();
        let side = field_text(&field, 33);
        let took = started.elapsed();
        assert!(
            took < std::time::Duration::from_secs(5),
            "{took:?} for {} bytes",
            field.len()
        );
        assert_eq!(side.text.len(), field.len());
    }
    assert_eq!(field_text("<div>x < 5 <b>y</b></div>", 33).text, "x < 5 y");
    let side = field_text("[sound:a.mp3][sound:b.mp3 &x &#65; &#x1F600;", 33);
    assert_eq!(side.text, "[소리: a.mp3][sound:b.mp3 &x A 😀");
    assert_eq!(side.media, ["a.mp3"]);
}

#[test]
fn a_field_is_cut_before_it_is_read() {
    let long = format!("{}TAIL", "x".repeat(MAX_FIELD_BYTES));
    let sides = note_sides(&[&long], usize::MAX, 33);
    assert_eq!(
        sides[0].text.len(),
        MAX_FIELD_BYTES,
        "cut before it is read"
    );
}

#[test]
fn html_reads_as_text_with_media_markers_and_no_script() {
    let side = field_text(
        "<div>Hello&nbsp;&amp; <b>world</b></div><div><img src=\"cat&#46;jpg\"></div>[sound:meow.mp3]<script>alert(1)</script>&#0;&unknown; x",
        33,
    );
    assert_eq!(
        side.text,
        "Hello & world\n[이미지: cat.jpg]\n[소리: meow.mp3]&#0;&unknown; x"
    );
    assert_eq!(side.media, ["cat.jpg", "meow.mp3"]);
}

#[test]
fn a_field_keeps_each_medium_once_and_no_more_than_a_card_shows_and_one() {
    // 256 KiB of the one sound a field may name and of 26,000 names each once, as R2's
    // probes: the field keeps each name once, and no more than 33 of them, whatever
    // the field names (6.4 times the field's bytes were held before, and every card of
    // the note compared its names one by one).
    let one_sound = "[sound:a]".repeat(256 * 1024 / 9);
    let mut many = String::new();
    for n in 0..26_000 {
        write!(many, "[sound:m{n:05}.mp3]").expect("a name");
    }
    let long_name = format!(
        "<img src=\"{}.jpg\">[sound:b]",
        "n".repeat(MAX_MEDIUM_NAME_BYTES)
    );
    let sides = note_sides(&[&one_sound, &many, &long_name], 100, 33);
    assert_eq!(sides[0].media, ["a"]);
    assert_eq!(sides[1].media.len(), 33);
    assert_eq!(sides[1].media[32], "m00032.mp3");
    assert_eq!(sides[2].media, ["b"], "a name no file may have is left out");
}
