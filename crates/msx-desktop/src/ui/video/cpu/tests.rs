use super::*;

fn frame(width: usize, height: usize, pixels: &[u8]) -> VideoFrame {
    VideoFrame {
        width,
        height,
        number: 0,
        pixels: pixels.iter().flat_map(|&c| [c; 3]).collect(),
    }
}

fn values(frame: &VideoFrame, size: [usize; 2], smooth: bool) -> Vec<u8> {
    scale(frame, size, smooth)
        .unwrap()
        .pixels
        .iter()
        .map(Color32::r)
        .collect()
}

#[test]
fn sharp_coverage_preserves_integer_blocks_and_only_blends_straddling_pixels() {
    let source = frame(2, 1, &[64, 192]);
    assert_eq!(values(&source, [6, 1], false), [64, 64, 64, 192, 192, 192]);
    assert_eq!(values(&source, [5, 1], false), [64, 64, 128, 192, 192]);
}

#[test]
fn sharp_preserves_enlarged_edges_when_the_other_axis_shrinks() {
    let columns = frame(2, 4, &[0, 255].repeat(4));
    let rows = frame(4, 2, &[0, 0, 0, 0, 255, 255, 255, 255]);
    assert_eq!(values(&columns, [4, 3], false), [0, 0, 255, 255].repeat(3));
    assert_eq!(values(&rows, [3, 4], false), [[0; 6], [255; 6]].concat());
    assert_eq!(values(&columns, [4, 3], true), [0, 64, 191, 255].repeat(3));
}

#[test]
fn cubic_interpolates_without_halos_on_step_edges_or_wrapping_across_borders() {
    let source = frame(4, 1, &[48, 48, 210, 210]);
    let pixels = values(&source, [32, 1], true);
    assert_eq!(&pixels[..12], &[48; 12]);
    assert_eq!(&pixels[20..], &[210; 12]);
    assert!(pixels[11..21].windows(2).all(|w| w[1] > w[0]));
}

#[test]
fn scanline_cache_preserves_orientation_and_averages_reduced_woven_frames() {
    let source = frame(1, 8, &[0, 20, 40, 60, 80, 100, 120, 140]);
    for smooth in [false, true] {
        assert_eq!(values(&source, [1, 4], smooth), [10, 50, 90, 130]);
        let pixels = values(&source, [1, 24], smooth);
        assert_eq!(
            pixels
                .iter()
                .skip(1)
                .step_by(3)
                .copied()
                .collect::<Vec<_>>(),
            [0, 20, 40, 60, 80, 100, 120, 140]
        );
    }
}

#[test]
fn invalid_inputs_are_rejected_before_allocation() {
    let source = frame(1, 1, &[128]);
    for size in [[0, 1], [1, 0], [usize::MAX, 1], [8192, 4321]] {
        assert!(scale(&source, size, true).is_none());
    }
    assert!(scale(&frame(1, 1, &[]), [4, 4], false).is_none());
    assert!(scale(&frame(usize::MAX, usize::MAX, &[]), [1, 1], true).is_none());
}
