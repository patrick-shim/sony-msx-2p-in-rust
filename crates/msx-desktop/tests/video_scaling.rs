use egui::{Color32, Rect, pos2, vec2};
use msx_desktop::ui::video::{
    TextureSampling, display_rect_physical, msx_display_grid, scaled_rgb, sharp_factors,
    texture_sampling,
};

fn integral(value: f32) {
    assert!(
        (value - value.round()).abs() < 0.001,
        "not a physical pixel: {value}"
    );
}

#[test]
fn fitted_video_has_exact_physical_four_by_three_units_at_fractional_dpi() {
    for ppp in [1.0, 1.25, 1.5, 2.0, 3.0] {
        for origin in [pos2(10.23, 20.71), pos2(-127.37, -44.81)] {
            for size in [vec2(901.37, 611.19), vec2(511.13, 771.51)] {
                let available = Rect::from_min_size(origin, size);
                for native in [
                    [256, 192],
                    [512, 192],
                    [256, 212],
                    [512, 212],
                    [256, 384],
                    [512, 384],
                    [256, 424],
                    [512, 424],
                ] {
                    let out = display_rect_physical(available, native, false, ppp);
                    assert!(out.is_finite() && available.contains_rect(out));
                    for edge in [out.left(), out.right(), out.top(), out.bottom()] {
                        integral(edge * ppp);
                    }
                    let w = (out.width() * ppp).round();
                    let h = (out.height() * ppp).round();
                    assert_eq!(w * 3.0, h * 4.0);
                    assert!(((out.center().x - available.center().x) * ppp).abs() <= 1.001);
                    assert!(((out.center().y - available.center().y) * ppp).abs() <= 1.001);
                    let space_w =
                        (available.right() * ppp).floor() - (available.left() * ppp).ceil();
                    let space_h =
                        (available.bottom() * ppp).floor() - (available.top() * ppp).ceil();
                    assert!(space_w - w < 4.001 || space_h - h < 3.001);
                }
            }
        }
    }
}

#[test]
fn integer_msx_zoom_preserves_one_logical_scale_across_dot_and_field_densities() {
    let available = Rect::from_min_size(pos2(17.31, 29.71), vec2(1100.37, 799.41));
    for ppp in [1.0, 1.25, 1.5, 2.0, 3.0] {
        for (native, grid) in [
            ([256, 192], [256, 192]),
            ([512, 192], [256, 192]),
            ([256, 384], [256, 192]),
            ([512, 384], [256, 192]),
            ([256, 212], [256, 212]),
            ([512, 212], [256, 212]),
            ([256, 424], [256, 212]),
            ([512, 424], [256, 212]),
        ] {
            let out = display_rect_physical(available, native, true, ppp);
            let sx = out.width() * ppp / grid[0] as f32;
            let sy = out.height() * ppp / grid[1] as f32;
            assert!(sx >= 1.0 && (sx - sy).abs() < 0.001);
            integral(sx);
            assert!(available.contains_rect(out));
            for edge in [out.left(), out.right(), out.top(), out.bottom()] {
                integral(edge * ppp);
            }
        }
    }
}

#[test]
fn logo_basic_and_interlace_have_the_same_pixels_extent_without_dropping_212_rows() {
    let available = Rect::from_min_size(pos2(0.0, 0.0), vec2(1600.0, 650.0));
    for native in [[256, 192], [512, 192], [256, 384], [512, 384]] {
        assert_eq!(
            display_rect_physical(available, native, true, 1.0).size(),
            vec2(768.0, 576.0)
        );
    }
    for native in [[256, 212], [512, 212], [256, 424], [512, 424]] {
        assert_eq!(
            display_rect_physical(available, native, true, 1.0).size(),
            vec2(768.0, 636.0)
        );
    }
    assert_eq!(msx_display_grid([512, 192]), [256, 192]);
    assert_eq!(msx_display_grid([512, 424]), [256, 212]);
    assert_eq!(msx_display_grid([2, 2]), [2, 2]);
}

#[test]
fn density_changes_keep_the_same_physical_rect_at_fractional_dpi_and_small_sizes() {
    for ppp in [1.0, 1.25, 1.5, 1.75, 2.0, 3.0] {
        for size in [vec2(49.3, 39.7), vec2(900.6, 601.7), vec2(3440.5, 1200.2)] {
            let available = Rect::from_min_size(pos2(-21.73, 13.19), size);
            for (height, woven) in [(192, 384), (212, 424)] {
                let expected = display_rect_physical(available, [256, height], true, ppp);
                for native in [[512, height], [256, woven], [512, woven]] {
                    let out = display_rect_physical(available, native, true, ppp);
                    assert_eq!(out, expected, "{native:?} at {ppp}DPI");
                    assert!(available.contains_rect(out));
                    for edge in [out.left(), out.right(), out.top(), out.bottom()] {
                        integral(edge * ppp);
                    }
                }
            }
        }
    }
}

#[test]
fn corrected_fractional_dots_use_sharp_expansion_and_integer_dots_use_nearest() {
    for (native, size, factors, linear) in [
        ([256, 192], vec2(768.0, 576.0), [1, 1], false),
        ([512, 192], vec2(768.0, 576.0), [2, 3], true),
        ([256, 384], vec2(768.0, 576.0), [3, 2], true),
        ([512, 384], vec2(768.0, 576.0), [2, 2], true),
        ([512, 424], vec2(768.0, 636.0), [2, 2], true),
        ([512, 192], vec2(1024.0, 384.0), [1, 1], false),
        ([256, 384], vec2(512.0, 384.0), [1, 1], false),
        ([512, 192], vec2(128.0, 96.0), [1, 1], true),
    ] {
        assert_eq!(
            texture_sampling(size, native),
            TextureSampling { factors, linear }
        );
    }
}

#[test]
fn sharp_texture_keeps_every_high_resolution_column_and_woven_row() {
    let mut rgb = Vec::with_capacity(512 * 424 * 3);
    for y in 0..424usize {
        for x in 0..512usize {
            rgb.extend_from_slice(&[
                (x & 255) as u8,
                (y & 255) as u8,
                ((x / 256) * 17 + y / 256) as u8,
            ]);
        }
    }
    let sampling = texture_sampling(vec2(768.0, 636.0), [512, 424]);
    let image = scaled_rgb(512, 424, &rgb, sampling.factors).unwrap();
    assert_eq!(image.size, [1024, 848]);
    for y in 0..424 {
        for x in 0..512 {
            let source = (y * 512 + x) * 3;
            assert_eq!(
                image.pixels[(y * 2) * image.size[0] + x * 2],
                Color32::from_rgb(rgb[source], rgb[source + 1], rgb[source + 2])
            );
        }
    }
    assert_eq!(image.pixels.last(), Some(&Color32::from_rgb(255, 167, 18)));
}

#[test]
fn invalid_geometry_and_unrepresentable_physical_extents_never_escape_as_nan() {
    let good = Rect::from_min_size(pos2(0.0, 0.0), vec2(640.0, 480.0));
    for ppp in [0.0, -1.0, f32::NAN, f32::INFINITY] {
        assert_eq!(
            display_rect_physical(good, [256, 192], false, ppp).size(),
            vec2(0.0, 0.0)
        );
    }
    for native in [[0, 192], [256, 0]] {
        assert_eq!(
            display_rect_physical(good, native, false, 1.0).size(),
            vec2(0.0, 0.0)
        );
    }
    for available in [
        Rect::from_min_max(pos2(f32::NAN, 0.0), pos2(100.0, 100.0)),
        Rect::from_min_max(pos2(0.0, 0.0), pos2(f32::INFINITY, 100.0)),
        Rect::from_min_size(pos2(0.0, 0.0), vec2(0.0, 100.0)),
        Rect::from_min_size(pos2(0.0, 0.0), vec2(100.0, 0.0)),
    ] {
        assert_eq!(
            display_rect_physical(available, [256, 192], false, 1.0).size(),
            vec2(0.0, 0.0)
        );
    }
    let huge = Rect::from_min_max(pos2(1.0e30, 1.0e30), pos2(2.0e30, 2.0e30));
    let out = display_rect_physical(huge, [256, 192], false, 1.0e20);
    assert!(
        out.is_finite(),
        "finite logical input overflowed physical geometry: {out:?}"
    );
}

#[test]
fn nearest_expansion_preserves_each_color_and_all_four_edges_without_mutating_rgb() {
    let rgb = vec![255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255];
    let before = rgb.clone();
    for factors in [[1, 1], [2, 3], [4, 4]] {
        let image = scaled_rgb(2, 2, &rgb, factors).unwrap();
        assert_eq!(image.size, [2 * factors[0], 2 * factors[1]]);
        for y in 0..image.size[1] {
            for x in 0..image.size[0] {
                let color = [Color32::RED, Color32::GREEN, Color32::BLUE, Color32::WHITE]
                    [(y / factors[1]) * 2 + x / factors[0]];
                assert_eq!(image.pixels[y * image.size[0] + x], color);
            }
        }
    }
    assert_eq!(rgb, before);
}

#[test]
fn expansion_factors_and_allocation_checks_are_bounded() {
    for size in [
        vec2(1.0, 1.0),
        vec2(1.0e30, 1.0e30),
        vec2(f32::INFINITY, f32::NAN),
    ] {
        for native in [[256, 212], [512, 424], [0, 0]] {
            assert!(
                sharp_factors(size, native)
                    .iter()
                    .all(|factor| (1..=4).contains(factor))
            );
        }
    }
    assert_eq!(sharp_factors(vec2(768.0, 636.0), [256, 212]), [3, 3]);
    for factors in [[0, 1], [1, 0], [5, 1], [1, 5], [usize::MAX, 1]] {
        assert!(scaled_rgb(1, 1, &[0, 0, 0], factors).is_none());
    }
    assert!(scaled_rgb(usize::MAX, 2, &[], [1, 1]).is_none());
    assert!(scaled_rgb(1, 1, &[0, 0], [1, 1]).is_none());
    assert!(scaled_rgb(0, 1, &[], [1, 1]).is_none());
}
