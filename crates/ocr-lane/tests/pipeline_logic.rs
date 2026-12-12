//! Pure-Rust pipeline logic tests (no ONNX models required; run in CI).

use image::{Rgb, RgbImage};

use fvoci_ocr_lane::assign::{
    HanjaFlag, LineQuad, RecognizedLine, assemble_regions, assign_lines_to_regions,
    sort_region_lines, split_cross_column_lines,
};
use fvoci_ocr_lane::crop::{
    MAX_CROP_SHORT_SIDE, crop_line_quad, crop_size, det_target_size, pack_rec_batch,
};
use fvoci_ocr_lane::ctc::CtcDecoder;
use fvoci_ocr_lane::dbnet::{DbConfig, extract_line_quads};
use fvoci_ocr_lane::geometry::{min_area_rect, order_points_clockwise};
use fvoci_ocr_lane::language::{
    ProbeSample, RecLineOutput, RecognizerFamily, ScriptCounts, decide_from_probes,
    finalize_language,
};
use fvoci_ocr_lane::layout::{
    LAYOUT_NMS_IOU_THRESHOLD, LAYOUT_SCORE_THRESHOLD, LayoutRegion, PageOrientation, RawLayoutBox,
    merge_adjacent_tables, page_orientation, postprocess_layout,
};
use fvoci_ocr_lane::placement::place_lines;
use fvoci_ocr_lane::probe::select_probe_indices;
use fvoci_ocr_lane::types::{ImageSize, Language, LanguageSource, Need, PixelBox, RegionSource};

fn make_quad(x1: f32, y1: f32, x2: f32, y2: f32) -> LineQuad {
    LineQuad {
        points: [[x1, y1], [x2, y1], [x2, y2], [x1, y2]],
        det_score: 0.9,
    }
}

fn make_region(label: &str, bbox: [u32; 4], order: f32) -> LayoutRegion {
    LayoutRegion {
        label: label.to_owned(),
        score: 0.92,
        bbox: PixelBox(bbox),
        reading_order: order,
    }
}

fn make_rec(text: &str, conf: f32) -> RecLineOutput {
    let char_count = text.chars().count();
    RecLineOutput {
        text: text.to_owned(),
        mean_conf: conf,
        char_confs: vec![conf; char_count],
    }
}

#[test]
fn layout_nms_and_reading_order_restores_two_column_order() {
    let raw = vec![
        // Right column appears earlier in raw output and scores above the left column (so
        // NMS keeps it first), but has reading_order = 2.0.
        RawLayoutBox {
            class_id: 22, // text
            score: 0.94,
            x1: 520.0,
            y1: 200.0,
            x2: 960.0,
            y2: 800.0,
            reading_order: 2.0,
        },
        // Left column has reading_order = 1.0.
        RawLayoutBox {
            class_id: 22, // text
            score: 0.93,
            x1: 40.0,
            y1: 200.0,
            x2: 480.0,
            y2: 800.0,
            reading_order: 1.0,
        },
        // Duplicate overlapping left column with lower score should be suppressed by NMS.
        RawLayoutBox {
            class_id: 22,
            score: 0.72,
            x1: 45.0,
            y1: 205.0,
            x2: 475.0,
            y2: 795.0,
            reading_order: 3.0,
        },
        // Title at top with reading_order = 0.0.
        RawLayoutBox {
            class_id: 6, // doc_title
            score: 0.95,
            x1: 40.0,
            y1: 40.0,
            x2: 960.0,
            y2: 140.0,
            reading_order: 0.0,
        },
        // Below score threshold should be dropped.
        RawLayoutBox {
            class_id: 22,
            score: 0.20,
            x1: 40.0,
            y1: 820.0,
            x2: 400.0,
            y2: 900.0,
            reading_order: 4.0,
        },
    ];

    let regions = postprocess_layout(
        &raw,
        ImageSize {
            width: 1000,
            height: 1000,
        },
        LAYOUT_SCORE_THRESHOLD,
        LAYOUT_NMS_IOU_THRESHOLD,
    );
    assert_eq!(regions.len(), 3, "expected title + left + right after NMS");
    assert_eq!(regions[0].label, "doc_title", "title must be first");
    assert_eq!(
        regions[1].bbox,
        PixelBox::new(40, 200, 480, 800),
        "left col second"
    );
    assert_eq!(
        regions[2].bbox,
        PixelBox::new(520, 200, 960, 800),
        "right col third"
    );
}

#[test]
fn adjacent_horizontally_overlapping_tables_merge_but_disjoint_or_separated_do_not() {
    let mut regions = vec![
        make_region("table", [100, 100, 900, 400], 1.0),
        make_region("table", [105, 420, 895, 700], 2.0),
        make_region("table", [100, 725, 900, 950], 3.0),
    ];
    merge_adjacent_tables(&mut regions, 1200);
    assert_eq!(
        regions.len(),
        1,
        "three stacked fragments merge into one table"
    );
    assert_eq!(
        regions[0].bbox,
        PixelBox::new(100, 100, 900, 950),
        "union box"
    );
    assert!(
        (regions[0].reading_order - 1.0).abs() < 1e-6,
        "merged table keeps earliest reading order"
    );

    // Side-by-side tables with no horizontal overlap stay separate.
    let mut side_by_side = vec![
        make_region("table", [50, 100, 450, 500], 1.0),
        make_region("table", [520, 100, 950, 500], 2.0),
    ];
    merge_adjacent_tables(&mut side_by_side, 1200);
    assert_eq!(side_by_side.len(), 2, "side-by-side tables must not merge");

    // Two tables separated by an intervening prose paragraph stay separate.
    let mut separated = vec![
        make_region("table", [100, 100, 900, 300], 1.0),
        make_region("text", [100, 305, 900, 340], 2.0),
        make_region("table", [100, 345, 900, 600], 3.0),
    ];
    merge_adjacent_tables(&mut separated, 1200);
    assert_eq!(separated.len(), 3, "intervening text prevents table merge");
}

#[test]
fn cross_column_line_is_split_and_assigned_to_two_columns_in_reading_order() {
    let regions = vec![
        make_region("text", [50, 100, 450, 600], 1.0),
        make_region("text", [520, 100, 920, 600], 2.0),
        make_region("image", [50, 650, 920, 900], 3.0),
    ];
    let raw_lines = vec![
        // Bridged across the gutter between x=450 and x=520.
        make_quad(60.0, 120.0, 900.0, 150.0),
        // Normal left-column line.
        make_quad(60.0, 170.0, 430.0, 200.0),
        // Line inside an image region (should be dropped).
        make_quad(100.0, 700.0, 400.0, 740.0),
    ];

    let split = split_cross_column_lines(&raw_lines, &regions);
    assert_eq!(split.len(), 4, "bridged line splits into 2 halves");
    let assignments = assign_lines_to_regions(&split, &regions);
    assert_eq!(
        assignments,
        vec![Some(0), Some(1), Some(0), None],
        "split halves go to left & right columns; image line is dropped"
    );

    let recognized = vec![
        RecognizedLine {
            quad: split[0],
            text: "Left line 1".to_owned(),
            confidence: 0.96,
            region_index: assignments[0],
        },
        RecognizedLine {
            quad: split[1],
            text: "Right line 1".to_owned(),
            confidence: 0.95,
            region_index: assignments[1],
        },
        RecognizedLine {
            quad: split[2],
            text: "Left line 2".to_owned(),
            confidence: 0.97,
            region_index: assignments[2],
        },
    ];
    let (out_regions, page_text) =
        assemble_regions(&regions, &recognized, (1000, 1000), HanjaFlag::None);
    assert_eq!(out_regions.len(), 2, "image region is omitted");
    assert_eq!(
        page_text, "Left line 1\nLeft line 2\n\nRight line 1",
        "two-column text must be read column by column, never interleaved"
    );
}

#[test]
fn vertical_japanese_regions_never_emit_tier1_text_and_flag_whole_page() {
    let regions = vec![
        make_region("header", [100, 20, 900, 60], 0.0),
        make_region("vertical_text", [500, 100, 920, 950], 1.0),
        make_region("vertical_text", [80, 100, 480, 950], 2.0),
    ];
    assert_eq!(
        page_orientation(&regions),
        PageOrientation::MostlyVertical,
        "page dominated by vertical_text must be flagged MostlyVertical"
    );

    let recognized = vec![
        RecognizedLine {
            quad: make_quad(120.0, 25.0, 400.0, 55.0),
            text: "鶴見大学紀要".to_owned(),
            confidence: 0.95,
            region_index: Some(0),
        },
        // Even if lines somehow carried text for vertical regions, assembly suppresses them.
        RecognizedLine {
            quad: make_quad(520.0, 120.0, 560.0, 800.0),
            text: "garbage".to_owned(),
            confidence: 0.60,
            region_index: Some(1),
        },
    ];
    let (out_regions, page_text) =
        assemble_regions(&regions, &recognized, (1000, 1000), HanjaFlag::None);
    assert_eq!(out_regions.len(), 3, "header + 2 vertical regions returned");
    assert_eq!(
        out_regions[0].source,
        RegionSource::Tier1,
        "header region produced by Tier 1"
    );
    assert_eq!(
        out_regions[1].source,
        RegionSource::Tier1,
        "unfulfilled vertical region carries tier1 source"
    );
    assert_eq!(
        out_regions[1].needs,
        Some(Need::Vertical),
        "vertical flag set"
    );
    assert!(
        out_regions[1].text.is_empty(),
        "vertical region text must be empty"
    );
    assert!(
        out_regions[2].text.is_empty(),
        "second vertical region text must be empty"
    );
    assert!(
        !page_text.contains("garbage"),
        "vertical text never leaks into page_text"
    );
}

#[test]
fn language_probe_breaks_latin_tie_with_hint_and_classifies_vertical_page_as_ja() {
    let latin_samples = vec![ProbeSample {
        ko: make_rec("Table 1. Summary of 2025 PCR results (n = 142)", 0.96),
        cjk: make_rec("Table 1. Summary of 2025 PCR results (n = 142)", 0.97),
    }];
    let tie = decide_from_probes(&latin_samples, Some(Language::Ko));
    assert_eq!(
        tie.family,
        RecognizerFamily::Korean,
        "hint breaks tie on Latin-only probes"
    );
    assert_eq!(
        tie.guess.source,
        LanguageSource::HintTiebreak,
        "marked as hint tiebreak"
    );

    let default_latin = decide_from_probes(&latin_samples, None);
    assert_eq!(
        default_latin.guess.code,
        Language::Latin,
        "Latin-only page with no hint defaults to Latin"
    );

    let vert_lang = finalize_language(
        &default_latin,
        ScriptCounts::default(),
        PageOrientation::MostlyVertical,
        None,
    );
    assert_eq!(
        vert_lang.code,
        Language::Ja,
        "suppressed vertical page classifies as ja"
    );

    let vert_header_lang = finalize_language(
        &default_latin,
        ScriptCounts::from_text("竹風和歌抄"),
        PageOrientation::MostlyVertical,
        None,
    );
    assert_eq!(
        vert_header_lang.code,
        Language::Ja,
        "vertical page with short Kanji-only running header still classifies as ja"
    );
}

#[test]
fn dbnet_extracts_and_unclips_synthetic_text_lines() {
    let w = 128;
    let h = 64;
    let mut prob = vec![0.0_f32; w * h];
    // Paint two horizontal text-line blobs in the probability map.
    for y in 10..18 {
        for x in 10..100 {
            prob[y * w + x] = 0.92;
        }
    }
    for y in 40..48 {
        for x in 20..110 {
            prob[y * w + x] = 0.88;
        }
    }

    let quads = extract_line_quads(
        &prob,
        w,
        h,
        ImageSize {
            width: 1280,
            height: 640,
        },
        DbConfig::default(),
    );
    assert_eq!(quads.len(), 2, "two synthetic blobs produce two line quads");
    assert!(
        quads[0].aabb()[1] < quads[1].aabb()[1],
        "lines are sorted top-to-bottom"
    );
    assert!(
        quads[0].width() > 800.0,
        "scaled width reflects 10x scale + unclip"
    );

    let rect = min_area_rect(&[[0.0, 0.0], [10.0, 0.0], [10.0, 4.0], [0.0, 4.0]])
        .expect("rectangle has minAreaRect");
    let unclipped = rect.unclip(1.6);
    assert!(
        unclipped.short_side() > rect.short_side(),
        "unclip expands rectangle outward"
    );
    let ordered = order_points_clockwise([[10.0, 4.0], [0.0, 0.0], [0.0, 4.0], [10.0, 0.0]]);
    assert_eq!(ordered[0], [0.0, 0.0], "tl first");
    assert_eq!(ordered[1], [10.0, 0.0], "tr second");
    assert_eq!(ordered[2], [10.0, 4.0], "br third");
    assert_eq!(ordered[3], [0.0, 4.0], "bl fourth");
}

#[test]
fn ctc_decoder_collapses_duplicates_and_strips_blanks() {
    let decoder = CtcDecoder::from_metadata("가\n나\n다");
    assert_eq!(decoder.vocab_size(), 5, "blank + 3 chars + trailing space");
    // Steps: [blank, 가(1), 가(1), blank, 가(1), 나(2), space(4), 다(3)] -> "가가나 다"
    let steps = 8;
    let vocab = 5;
    let mut logits = vec![0.01_f32; steps * vocab];
    let picks = [
        (0, 0.99),
        (1, 0.95),
        (1, 0.93),
        (0, 0.98),
        (1, 0.90),
        (2, 0.96),
        (4, 0.92),
        (3, 0.94),
    ];
    for (t, &(idx, p)) in picks.iter().enumerate() {
        logits[t * vocab + idx] = p;
    }

    let lines = decoder
        .decode_batch(&logits, 1, steps, vocab)
        .expect("logits of the decoder's shape");
    assert_eq!(lines.len(), 1, "single batch item");
    assert_eq!(
        lines[0].text, "가가나 다",
        "CTC duplicate collapse + blank separation"
    );
    assert_eq!(
        lines[0].char_confs.len(),
        5,
        "per-char confidences match char count"
    );
    assert!(
        lines[0].mean_conf > 0.92,
        "mean confidence reflects emitted chars"
    );
}

#[test]
fn crop_rotates_tall_vertical_strip_and_batch_pads_to_48px_height() {
    let img = RgbImage::from_pixel(200, 200, Rgb([240, 240, 240]));
    let horiz = crop_line_quad(&img, make_quad(10.0, 10.0, 150.0, 34.0));
    assert!(
        horiz.width() > horiz.height(),
        "horizontal line stays landscape"
    );

    let tall = crop_line_quad(&img, make_quad(10.0, 10.0, 30.0, 150.0));
    assert!(
        tall.width() > tall.height(),
        "tall strip (h/w >= 1.5) rotates 90 deg CCW into landscape"
    );

    let (tensor, batch_w) = pack_rec_batch(&[&horiz, &tall]);
    assert!(
        batch_w >= 320,
        "batch width respects minimum 320px base width"
    );
    assert_eq!(
        tensor.len(),
        2 * 3 * 48 * batch_w,
        "tensor matches [B, 3, 48, W]"
    );

    // Probe selection skips vertical regions.
    let regions = vec![
        make_region("vertical_text", [0, 0, 500, 1000], 0.0),
        make_region("text", [520, 0, 1000, 1000], 1.0),
    ];
    let lines = vec![
        make_quad(100.0, 100.0, 200.0, 130.0),
        make_quad(540.0, 100.0, 900.0, 130.0),
    ];
    let picks = select_probe_indices(&lines, &[Some(0), Some(1)], &regions, 6);
    assert_eq!(
        picks,
        vec![1],
        "probe selection skips vertical_text regions"
    );
}

#[test]
fn one_stray_glyph_of_the_other_script_leaves_no_room_for_a_wrong_hint() {
    // Six Kana read at 0.98 by the CJK recognizer; the Korean recognizer reads the same
    // line with one Hangul at 0.96. The Korean side has too little evidence to be a script.
    let samples = [ProbeSample {
        ko: make_rec("가", 0.96),
        cjk: make_rec("あいうえおか", 0.98),
    }];
    for hint in [None, Some(Language::Ko)] {
        let decision = decide_from_probes(&samples, hint);
        assert_eq!(
            decision.family,
            RecognizerFamily::CjkLatin,
            "the Kana decide, hint {hint:?}"
        );
        assert_eq!(
            decision.guess.code,
            Language::Ja,
            "Kana are Japanese, hint {hint:?}"
        );
    }
}

#[test]
fn nearby_rows_never_chain_into_one() {
    let line = |text: &str, x: f32, top: f32, height: f32| RecognizedLine {
        quad: make_quad(x, top, x + 80.0, top + height),
        text: text.to_owned(),
        confidence: 0.95,
        region_index: Some(0),
    };
    let order = |lines: &[RecognizedLine]| {
        let mut refs: Vec<&RecognizedLine> = lines.iter().collect();
        sort_region_lines(&mut refs);
        refs.iter()
            .map(|line| line.text.clone())
            .collect::<Vec<_>>()
    };

    // Three short rows 8 px apart, each starting farther left than the one above.
    let rows = [
        line("first", 300.0, 10.0, 7.0),
        line("second", 200.0, 18.0, 7.0),
        line("third", 100.0, 26.0, 7.0),
    ];
    assert_eq!(order(&rows), ["first", "second", "third"], "top to bottom");

    // Two lines of one row, the right one detected 4 px higher, read left to right.
    let row = [
        line("right", 300.0, 10.0, 30.0),
        line("left", 100.0, 14.0, 30.0),
    ];
    assert_eq!(order(&row), ["left", "right"], "one row, left to right");

    // A skewed table row: each cell starts 4 px higher than the one to its left, 16 px in all.
    let skewed: Vec<RecognizedLine> = (0..5_u8)
        .rev()
        .map(|cell| {
            let at = f32::from(cell);
            line(
                &format!("cell {cell}"),
                100.0 + at * 120.0,
                26.0 - at * 4.0,
                20.0,
            )
        })
        .collect();
    assert_eq!(
        order(&skewed),
        ["cell 0", "cell 1", "cell 2", "cell 3", "cell 4"],
        "a skewed row stays one row, left to right"
    );
}

#[test]
fn the_detector_input_keeps_the_maximum_side_and_the_pages_aspect() {
    // Ordinary pages are sized as before: an A4 page at 200 dpi, and a small scan.
    assert_eq!(
        det_target_size(1654, 2339, 2000),
        (1408, 1984),
        "A4 at 200 dpi"
    );
    assert_eq!(
        det_target_size(500, 700, 2000),
        (736, 1024),
        "small scan, scaled up"
    );

    // A wide strip: its short side cannot reach 736 without its long side passing 2000.
    let (width, height) = det_target_size(3000, 450, 2000);
    assert!(
        width <= 2016 && height <= 2016,
        "within the maximum: {width}x{height}"
    );
    let aspect = f64::from(width) / f64::from(height);
    assert!(
        (aspect - 3000.0 / 450.0).abs() < 0.5,
        "the aspect is kept: {width}x{height}"
    );
}

#[test]
fn the_probe_takes_only_lines_that_are_read() {
    // A readable text region, and lines inside a figure, which are not read: wider, so a
    // probe that ranked them would take them first.
    let mut regions = vec![
        make_region("text", [0, 0, 600, 1000], 0.0),
        make_region("image", [650, 0, 1700, 400], 1.0),
    ];
    let mut lines = Vec::new();
    for row in 0..6_u8 {
        let top = f32::from(row) * 60.0;
        lines.push(make_quad(20.0, top, 320.0, top + 30.0));
        lines.push(make_quad(700.0, top, 1600.0, top + 30.0));
    }
    let assignments = place_lines(&lines, &mut regions);
    assert_eq!(regions.len(), 2, "no line was missed by the layout");
    let picked = select_probe_indices(&lines, &assignments, &regions, 6);
    assert_eq!(picked.len(), 6, "six lines are probed: {picked:?}");
    assert!(
        picked.iter().all(|&idx| assignments[idx] == Some(0)),
        "only lines inside a readable region: {picked:?}"
    );
}

#[test]
fn a_line_crop_is_the_size_known_from_its_quad_and_at_most_256_across() {
    let page = RgbImage::from_pixel(3000, 3000, Rgb([255, 255, 255]));
    let quads = [
        ("a line of text", make_quad(100.0, 100.0, 900.0, 140.0)),
        (
            "a vertical line, turned",
            make_quad(100.0, 100.0, 140.0, 900.0),
        ),
        ("a page-sized box", make_quad(0.0, 0.0, 2900.0, 2900.0)),
        ("a tall wide box", make_quad(0.0, 0.0, 2900.0, 800.0)),
    ];
    for (what, quad) in quads {
        let crop = crop_line_quad(&page, quad);
        assert_eq!(
            crop.dimensions(),
            crop_size(quad),
            "{what}: the size the batches sort by"
        );
        assert!(
            crop.width().min(crop.height()) <= MAX_CROP_SHORT_SIDE,
            "{what}: {}x{} across at most {MAX_CROP_SHORT_SIDE}",
            crop.width(),
            crop.height()
        );
    }
    assert_eq!(
        crop_size(make_quad(100.0, 100.0, 900.0, 140.0)),
        (800, 40),
        "an ordinary line keeps its resolution"
    );
}

/// A line whose glyphs were read with these confidences, one for each character.
fn rec_read_as(text: &str, char_confs: &[f32]) -> RecLineOutput {
    assert_eq!(text.chars().count(), char_confs.len(), "one score a glyph");
    let mean_conf =
        char_confs.iter().sum::<f32>() / f32::from(u8::try_from(char_confs.len()).expect("short"));
    RecLineOutput {
        text: text.to_owned(),
        mean_conf,
        char_confs: char_confs.to_vec(),
    }
}

#[test]
fn kana_guessed_under_the_bar_do_not_make_a_chinese_line_japanese() {
    // Three Han read at 0.99 and three Kana guessed at 0.40: the line's mean (0.695) keeps
    // it, but only the Han are evidence, and three Han are Chinese.
    let samples = [ProbeSample {
        ko: make_rec("", 0.0),
        cjk: rec_read_as("中文字あいう", &[0.99, 0.99, 0.99, 0.40, 0.40, 0.40]),
    }];
    for hint in [None, Some(Language::Zh)] {
        let decision = decide_from_probes(&samples, hint);
        assert_eq!(decision.family, RecognizerFamily::CjkLatin, "hint {hint:?}");
        assert_eq!(decision.guess.code, Language::Zh, "hint {hint:?}");
        // The page's answer holds the same line: its guessed Kana count for nothing there
        // either (counted from the text, the three Kana made the page Japanese).
        let page = finalize_language(
            &decision,
            ScriptCounts::confident(&samples[0].cjk),
            PageOrientation::Horizontal,
            hint,
        );
        assert_eq!(page.code, Language::Zh, "the page, hint {hint:?}");
    }
}

#[test]
fn a_page_of_digits_keeps_the_language_its_caller_named() {
    // "123" shows no script: the hint decides the probe, and the page's Latin-only text
    // does not turn the hint's Chinese or Japanese into Latin (as it never turned Korean).
    let samples = [ProbeSample {
        ko: make_rec("123", 0.99),
        cjk: make_rec("123", 0.99),
    }];
    for hint in [Language::Zh, Language::Ja, Language::Ko] {
        let decision = decide_from_probes(&samples, Some(hint));
        assert_eq!(
            decision.guess.source,
            LanguageSource::HintTiebreak,
            "{hint:?}"
        );
        let page = finalize_language(
            &decision,
            ScriptCounts::from_text("123"),
            PageOrientation::Horizontal,
            Some(hint),
        );
        assert_eq!(page.code, hint, "the page keeps {hint:?}");
        assert_eq!(page.source, LanguageSource::HintTiebreak, "{hint:?}");
    }
    let decision = decide_from_probes(&samples, None);
    let page = finalize_language(
        &decision,
        ScriptCounts::from_text("123"),
        PageOrientation::Horizontal,
        None,
    );
    assert_eq!(
        page.code,
        Language::Latin,
        "without a hint, digits are Latin"
    );
}

#[test]
fn hangul_guessed_under_the_bar_do_not_outweigh_hangul_read_clearly() {
    // Line 1: the Korean recognizer reads three Hangul at 0.95, the CJK one three Han at
    // 0.85. Line 2 is no Korean: the Korean recognizer guesses thirty Hangul at 0.10 where
    // the CJK one reads thirty ASCII letters at 0.99. Line 2 holds no confident native glyph
    // on either side, so it weighs nothing, and line 1 is Korean.
    let samples = [
        ProbeSample {
            ko: make_rec("가나다", 0.95),
            cjk: make_rec("中文文", 0.85),
        },
        ProbeSample {
            ko: make_rec(&"가".repeat(30), 0.10),
            cjk: make_rec(&"a".repeat(30), 0.99),
        },
    ];
    let decision = decide_from_probes(&samples, None);
    assert_eq!(decision.family, RecognizerFamily::Korean);
    assert_eq!(decision.guess.code, Language::Ko);
}

#[test]
fn a_horizontal_line_outside_every_region_is_read_where_it_stands() {
    // Two columns; the layout found the left column, a small figure atop the right one and
    // the right column below it, and missed the rest.
    let mut regions = vec![
        make_region("text", [0, 300, 480, 900], 0.0),
        make_region("image", [520, 300, 700, 420], 1.0),
        make_region("text", [520, 450, 1000, 900], 2.0),
    ];
    let lines = vec![
        make_quad(50.0, 100.0, 950.0, 130.0), // 0: a running header, missed
        make_quad(20.0, 320.0, 460.0, 350.0), // 1: the left column
        make_quad(720.0, 310.0, 1000.0, 340.0), // 2: a paragraph beside the figure, missed
        make_quad(720.0, 350.0, 1000.0, 380.0), // 3: its second line, missed
        make_quad(705.0, 400.0, 735.0, 420.0), // 4: a tick of the figure, beside it
        make_quad(488.0, 300.0, 512.0, 600.0), // 5: a vertical line in the gutter
        make_quad(540.0, 470.0, 980.0, 500.0), // 6: the right column
        make_quad(50.0, 950.0, 950.0, 980.0), // 7: a footer, missed
    ];
    let assignments = place_lines(&lines, &mut regions);
    let labels: Vec<&str> = regions.iter().map(|region| region.label.as_str()).collect();
    assert_eq!(
        labels,
        ["text", "text", "image", "text", "text", "text"],
        "the header first, the paragraph after the figure, the footer last"
    );
    assert_eq!(regions[0].bbox, PixelBox::new(50, 100, 950, 130));
    assert_eq!(regions[3].bbox, PixelBox::new(720, 310, 1000, 380));
    assert_eq!(
        assignments,
        [
            Some(0),
            Some(1),
            Some(3),
            Some(3),
            None,
            None,
            Some(4),
            Some(5)
        ],
        "the figure's tick and the vertical line are not read"
    );

    let mut probed = select_probe_indices(&lines, &assignments, &regions, 8);
    probed.sort_unstable();
    assert_eq!(probed, [0, 1, 2, 3, 6, 7], "every line read is probed");

    let texts = [
        (0, "header"),
        (1, "left"),
        (2, "beside one"),
        (3, "beside two"),
        (6, "right"),
        (7, "footer"),
    ];
    let recognized: Vec<RecognizedLine> = texts
        .iter()
        .map(|&(idx, text)| RecognizedLine {
            quad: lines[idx],
            text: text.to_owned(),
            confidence: 0.9,
            region_index: assignments[idx],
        })
        .collect();
    let (out, text) = assemble_regions(&regions, &recognized, (1000, 1000), HanjaFlag::None);
    assert_eq!(out.len(), 5, "every region read; the figure is skipped");
    assert_eq!(
        text, "header\n\nleft\n\nbeside one\nbeside two\n\nright\n\nfooter",
        "in reading order"
    );

    // With no layout region, every line is read by the whole-page fallback: none is added.
    let mut none = Vec::new();
    assert_eq!(place_lines(&lines, &mut none), vec![None; lines.len()]);
    assert_eq!(none.len(), 0, "no region is added");
}
