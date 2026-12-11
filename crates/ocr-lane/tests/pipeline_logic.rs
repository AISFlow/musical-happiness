//! Pure-Rust pipeline logic tests (no ONNX models required; run in CI).

use image::{Rgb, RgbImage};

use fvoci_ocr_lane::assign::{
    HanjaFlag, LineQuad, RecognizedLine, assemble_regions, assign_lines_to_regions,
    split_cross_column_lines,
};
use fvoci_ocr_lane::crop::{crop_line_quad, pack_rec_batch};
use fvoci_ocr_lane::ctc::CtcDecoder;
use fvoci_ocr_lane::dbnet::{DbConfig, extract_line_quads};
use fvoci_ocr_lane::geometry::{min_area_rect, order_points_clockwise};
use fvoci_ocr_lane::hanja::{HanjaSignals, count_confident_han_in_probes, should_flag_hanja};
use fvoci_ocr_lane::language::{
    ProbeSample, RecLineOutput, RecognizerFamily, decide_from_probes, finalize_language,
};
use fvoci_ocr_lane::layout::{
    LAYOUT_NMS_IOU_THRESHOLD, LAYOUT_SCORE_THRESHOLD, LayoutRegion, PageOrientation, RawLayoutBox,
    merge_adjacent_tables, page_orientation, postprocess_layout,
};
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
        // Right column appears earlier in raw output but has reading_order = 2.0.
        RawLayoutBox {
            class_id: 22, // text
            score: 0.90,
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
fn language_probe_chooses_right_script_and_overrides_wrong_hints() {
    // Recorded Korean probe output: PP-OCRv5 Korean has high confidence, PP-OCRv6 has low.
    let ko_samples = vec![
        ProbeSample {
            ko: make_rec("신종 감염병 원인병원체 규명을 위한 PCR 기반 검사법", 0.97),
            cjk: make_rec("新終感炎病原因病原体", 0.61),
        },
        ProbeSample {
            ko: make_rec("질병관리청 감염병진단분석국 고위험병원체분석과", 0.96),
            cjk: make_rec("疾病管理厅分析课", 0.58),
        },
    ];
    let ko_withheld = decide_from_probes(&ko_samples, None);
    assert_eq!(
        ko_withheld.family,
        RecognizerFamily::Korean,
        "KO withheld picks Korean model"
    );
    assert_eq!(
        ko_withheld.guess.code,
        Language::Ko,
        "KO withheld detects ko"
    );
    assert_eq!(
        ko_withheld.guess.source,
        LanguageSource::Detected,
        "detected visually"
    );

    // Wrong hint (`ja`) on a Korean page must NOT override strong Korean evidence.
    let ko_wrong_hint = decide_from_probes(&ko_samples, Some(Language::Ja));
    assert_eq!(
        ko_wrong_hint.family,
        RecognizerFamily::Korean,
        "wrong ja hint overridden on KO"
    );
    assert_eq!(
        ko_wrong_hint.guess.code,
        Language::Ko,
        "KO beats wrong ja hint"
    );

    // Recorded Japanese probe output: PP-OCRv6 has high confidence with Kana + Kanji.
    let ja_samples = vec![
        ProbeSample {
            ko: make_rec("정량적 이해를 위한 농도", 0.54),
            cjk: make_rec("凝固過程における溶質濃度分布の定量的理解", 0.98),
        },
        ProbeSample {
            ko: make_rec("실험 결과에 대하여", 0.52),
            cjk: make_rec("本研究では鉄鋼材料の偏析挙動を解析した", 0.97),
        },
    ];
    let ja_withheld = decide_from_probes(&ja_samples, None);
    assert_eq!(
        ja_withheld.family,
        RecognizerFamily::CjkLatin,
        "JA withheld picks CJK model"
    );
    assert_eq!(
        ja_withheld.guess.code,
        Language::Ja,
        "JA withheld detects ja via Kana"
    );

    // Wrong hint (`ko`) on a Japanese page must NOT override strong Japanese evidence.
    let ja_wrong_hint = decide_from_probes(&ja_samples, Some(Language::Ko));
    assert_eq!(
        ja_wrong_hint.family,
        RecognizerFamily::CjkLatin,
        "wrong ko hint overridden on JA"
    );
    assert_eq!(
        ja_wrong_hint.guess.code,
        Language::Ja,
        "JA beats wrong ko hint"
    );

    // Recorded Chinese probe output: PP-OCRv6 high confidence with Hanzi and zero Kana.
    let zh_samples = vec![ProbeSample {
        ko: make_rec("이산 멤리스터 복소수", 0.51),
        cjk: make_rec("离散忆阻器复值高斯混沌模型的动力学分析", 0.98),
    }];
    let zh_withheld = decide_from_probes(&zh_samples, None);
    assert_eq!(
        zh_withheld.family,
        RecognizerFamily::CjkLatin,
        "ZH withheld picks CJK model"
    );
    assert_eq!(
        zh_withheld.guess.code,
        Language::Zh,
        "ZH withheld detects zh"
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

    let vert_lang = finalize_language(&default_latin, "", PageOrientation::MostlyVertical, None);
    assert_eq!(
        vert_lang.code,
        Language::Ja,
        "suppressed vertical page classifies as ja"
    );

    let vert_header_lang = finalize_language(
        &default_latin,
        "竹風和歌抄",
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
fn hanja_flag_separates_korean_hanja_pages_from_clean_korean_pages() {
    // Clean modern Korean page (no Hanja): must NOT trigger flag.
    let clean_ko = HanjaSignals {
        prose_lines: 34,
        low_conf_line_ratio: 0.03,
        mean_prose_conf: 0.965,
        char_density: 1.02,
        dropped_line_ratio: 0.0,
        probe_confident_han: 0,
        probe_han_ratio: 0.0,
    };
    assert!(
        !should_flag_hanja(clean_ko),
        "clean Korean paper must not flag hanja"
    );

    // Korean + Hanja humanities page: PP-OCRv6 probe spots confident Hanja while KO conf dips.
    let probe_samples = vec![ProbeSample {
        ko: make_rec("를 통해 본 의 해석 연구", 0.81),
        cjk: make_rec("大學直指保晩齋徐命膺大學", 0.94),
    }];
    let (han_count, native_total) = count_confident_han_in_probes(&probe_samples, 0.85);
    assert_eq!(han_count, 12, "all 12 confident Hanja chars counted");
    assert!(
        native_total >= 18,
        "native total combines Hangul + confident Hanja"
    );

    let hanja_page = HanjaSignals {
        prose_lines: 28,
        low_conf_line_ratio: 0.32,
        mean_prose_conf: 0.86,
        char_density: 0.78,
        dropped_line_ratio: 0.07,
        probe_confident_han: han_count,
        probe_han_ratio: 0.28,
    };
    assert!(
        should_flag_hanja(hanja_page),
        "Korean+Hanja page must flag hanja"
    );

    // Pure classic dropped-glyph fallback (even if probe saw zero Hanja):
    let dropped_only = HanjaSignals {
        prose_lines: 20,
        low_conf_line_ratio: 0.45,
        mean_prose_conf: 0.79,
        char_density: 0.70,
        dropped_line_ratio: 0.15,
        probe_confident_han: 0,
        probe_han_ratio: 0.0,
    };
    assert!(
        should_flag_hanja(dropped_only),
        "severe dropped-glyph Korean page triggers classic fallback"
    );

    // Silent-drop 300 dpi Hanja page: PP-OCRv5 Korean keeps high conf on Hangul while
    // dropping crisp Hanja into CTC blanks, caught by dense confident Hanja in PP-OCRv6 probe.
    let silent_drop_hanja = HanjaSignals {
        prose_lines: 31,
        low_conf_line_ratio: 0.065,
        mean_prose_conf: 0.951,
        char_density: 1.02,
        dropped_line_ratio: 0.0,
        probe_confident_han: 88,
        probe_han_ratio: 0.257,
    };
    assert!(
        should_flag_hanja(silent_drop_hanja),
        "silent-drop 300 dpi Hanja page must still flag hanja"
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

    let lines = decoder.decode_batch(&logits, 1, steps, vocab);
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
