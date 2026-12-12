//! Edge inputs of the geometry and post-processing steps: three columns, boxes off the
//! page, unordered reading orders, degenerate maps and points, and very long lines.

use fvoci_ocr_lane::assign::{LineQuad, assign_lines_to_regions, split_cross_column_lines};
use fvoci_ocr_lane::crop::crop_size;
use fvoci_ocr_lane::ctc::CtcDecoder;
use fvoci_ocr_lane::dbnet::{DbConfig, extract_line_quads};
use fvoci_ocr_lane::geometry::min_area_rect;
use fvoci_ocr_lane::hanja::compute_hanja_signals;
use fvoci_ocr_lane::layout::{
    LAYOUT_NMS_IOU_THRESHOLD, LAYOUT_SCORE_THRESHOLD, LayoutRegion, RawLayoutBox,
    postprocess_layout,
};
use fvoci_ocr_lane::types::{ImageSize, PixelBox};

fn quad(x1: f32, y1: f32, x2: f32, y2: f32) -> LineQuad {
    LineQuad {
        points: [[x1, y1], [x2, y1], [x2, y2], [x1, y2]],
        det_score: 0.9,
    }
}

fn region(bbox: [u32; 4], order: f32) -> LayoutRegion {
    LayoutRegion {
        label: "text".to_owned(),
        score: 0.92,
        bbox: PixelBox(bbox),
        reading_order: order,
    }
}

fn raw(score: f32, [x1, y1, x2, y2]: [f32; 4], reading_order: f32) -> RawLayoutBox {
    RawLayoutBox {
        class_id: 22, // text
        score,
        x1,
        y1,
        x2,
        y2,
        reading_order,
    }
}

const PAGE: ImageSize = ImageSize {
    width: 1000,
    height: 1000,
};

#[test]
fn a_line_across_three_columns_is_split_at_both_gutters() {
    let regions = [
        region([0, 0, 100, 500], 0.0),
        region([120, 0, 220, 500], 1.0),
        region([240, 0, 340, 500], 2.0),
    ];
    let split = split_cross_column_lines(&[quad(10.0, 50.0, 330.0, 70.0)], &regions);
    assert_eq!(split.len(), 3, "one piece a column: {split:?}");
    assert_eq!(
        assign_lines_to_regions(&split, &regions),
        [Some(0), Some(1), Some(2)],
        "each piece goes to its own column"
    );
    // Two columns split as before.
    let split = split_cross_column_lines(&[quad(10.0, 50.0, 210.0, 70.0)], &regions[..2]);
    assert_eq!(split.len(), 2, "two columns, two pieces");
}

#[test]
fn a_box_off_the_page_never_suppresses_one_on_it() {
    // The higher-scored box lies left of the page and clamps to nothing; before NMS saw the
    // page, its IoU of 0.91 with the second removed the one box that is on the page.
    let regions = postprocess_layout(
        &[
            raw(0.90, [-100.0, 10.0, 0.0, 110.0], 0.0),
            raw(0.80, [-100.0, 10.0, 10.0, 110.0], 1.0),
        ],
        PAGE,
        LAYOUT_SCORE_THRESHOLD,
        LAYOUT_NMS_IOU_THRESHOLD,
    );
    let boxes: Vec<PixelBox> = regions.iter().map(|region| region.bbox).collect();
    assert_eq!(boxes, [PixelBox::new(0, 10, 10, 110)]);
}

#[test]
fn a_region_without_a_reading_order_goes_last() {
    // (order, top): (0, 30), (1, 10) and (NaN, 20). Compared as before, NaN tied with both
    // and fell back to the top, which is no order: the NaN region sorts last.
    let boxes = [
        ([10.0, 20.0, 90.0, 40.0], f32::NAN),
        ([110.0, 10.0, 190.0, 30.0], 1.0),
        ([210.0, 30.0, 290.0, 50.0], 0.0),
    ];
    for rotation in 0..boxes.len() {
        let mut input: Vec<RawLayoutBox> = boxes
            .iter()
            .map(|&(bbox, order)| raw(0.9, bbox, order))
            .collect();
        input.rotate_left(rotation);
        let regions = postprocess_layout(
            &input,
            PAGE,
            LAYOUT_SCORE_THRESHOLD,
            LAYOUT_NMS_IOU_THRESHOLD,
        );
        let tops: Vec<u32> = regions.iter().map(|region| region.bbox.y1()).collect();
        assert_eq!(tops, [30, 10, 20], "input rotated by {rotation}");
    }
}

#[test]
fn degenerate_probability_maps_give_no_lines() {
    let full = vec![1.0_f32; 100];
    let none = DbConfig {
        max_candidates: 0,
        ..DbConfig::default()
    };
    assert!(
        extract_line_quads(&full, 10, 10, PAGE, none).is_empty(),
        "no candidates allowed, none processed"
    );
    assert!(
        extract_line_quads(&[], usize::MAX, 2, PAGE, DbConfig::default()).is_empty(),
        "a map whose size overflows is no map"
    );

    // One NaN in a map of ones: the box around it has no mean score, so it is no line.
    let mut with_nan = vec![1.0_f32; 400];
    with_nan[10 * 20 + 10] = f32::NAN;
    let quads = extract_line_quads(&with_nan, 20, 20, PAGE, DbConfig::default());
    assert!(
        quads.iter().all(|line| line.det_score.is_finite()),
        "every line has a score: {quads:?}"
    );
}

#[test]
fn collinear_points_make_a_rectangle_of_no_width() {
    for (what, points) in [
        ("two points on a diagonal", vec![[0.0, 0.0], [4.0, 4.0]]),
        (
            "three on a diagonal",
            vec![[0.0, 0.0], [2.0, 2.0], [4.0, 4.0]],
        ),
        ("one point", vec![[3.0, 3.0]]),
        ("one point twice", vec![[3.0, 3.0], [3.0, 3.0]]),
    ] {
        let rect = min_area_rect(&points).expect(what);
        assert!(
            rect.short_side().abs() < 1e-4,
            "{what}: {}",
            rect.short_side()
        );
    }
}

#[test]
fn a_very_long_line_keeps_its_aspect_when_it_is_scaled_down() {
    // 11999 x 100: the long side caps at 8192, and the short side scales by the same
    // factor (100 * 8192 / 11999 = 68), not left at 100.
    assert_eq!(crop_size(quad(0.0, 0.0, 11999.0, 100.0)), (8192, 68));
    // Within both caps, a line keeps its size; a tall one is capped across at 256.
    assert_eq!(crop_size(quad(0.0, 0.0, 800.0, 40.0)), (800, 40));
    assert_eq!(crop_size(quad(0.0, 0.0, 2000.0, 500.0)), (1024, 256));
}

#[test]
fn a_decoder_refuses_logits_of_another_shape() {
    let decoder = CtcDecoder::from_metadata("a\nb");
    let vocab = decoder.vocab_size();
    let error = decoder
        .decode_batch(&[], 1, 1, vocab)
        .expect_err("no values for one step");
    assert_eq!(error.len, 0);
    assert!(
        decoder
            .decode_batch(&vec![0.0; 2 * vocab], 1, 2, vocab + 1)
            .is_err(),
        "another vocabulary"
    );
    assert!(
        decoder.decode_batch(&[], usize::MAX, 2, vocab).is_err(),
        "a size that overflows"
    );
    // [1, 2, vocab]: "a" then "b", each scored 0.9.
    let mut logits = vec![0.0; 2 * vocab];
    logits[1] = 0.9;
    logits[vocab + 2] = 0.9;
    let lines = decoder
        .decode_batch(&logits, 1, 2, vocab)
        .expect("its shape");
    assert_eq!(lines[0].text, "ab");
}

#[test]
fn hanja_signals_need_one_assignment_and_one_output_a_line() {
    let lines = [quad(0.0, 0.0, 100.0, 20.0)];
    for (assignments, outputs) in [(&[][..], &[None][..]), (&[None][..], &[][..])] {
        let error = compute_hanja_signals(&lines, assignments, &[], outputs, &[])
            .expect_err("one line, unmatched slices");
        assert_eq!(error.lines, 1);
    }
    assert!(
        compute_hanja_signals(&lines, &[None], &[], &[None], &[]).is_ok(),
        "a line not read is no mismatch"
    );
}
