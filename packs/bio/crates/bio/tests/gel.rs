//! The virtual gel (S3 spec §3.7): where bands run, what clips, how bright they are.

use bench_bio::{BioError, Ladder, Sample, gel, gel_range};

fn sample(name: &str, lengths: &[usize]) -> Sample {
    Sample { name: name.into(), lengths: lengths.to_vec() }
}

fn lane_of(lengths: &[usize], percent: f64) -> Vec<bench_bio::Band> {
    let lanes = gel(&[sample("s", lengths)], percent, Ladder::None).expect("a gel");
    assert_eq!(lanes.len(), 1);
    lanes.into_iter().next().map(|l| l.bands).unwrap_or_default()
}

#[test]
fn bands_run_in_length_order() {
    let bands = lane_of(&[600, 4000, 1500, 900, 2500], 1.0);
    assert_eq!(bands.len(), 5);
    let lengths: Vec<usize> = bands.iter().map(|b| b.length).collect();
    assert_eq!(lengths, [4000, 2500, 1500, 900, 600], "longest first: nearest the well");
    for pair in bands.windows(2) {
        assert!(pair[0].y < pair[1].y, "{} bp at {} should be above {} bp at {}", pair[0].length, pair[0].y, pair[1].length, pair[1].y);
    }
    assert!(bands.iter().all(|b| !b.clipped && (0.0..=1.0).contains(&b.y)), "{bands:?}");
}

#[test]
fn the_resolving_range_comes_from_the_percentage() {
    assert_eq!(gel_range(0.5), Some((1_000, 30_000)));
    assert_eq!(gel_range(0.8), Some((800, 12_000)));
    assert_eq!(gel_range(1.0), Some((500, 10_000)));
    assert_eq!(gel_range(1.5), Some((200, 4_000)));
    assert_eq!(gel_range(2.0), Some((50, 2_000)));
    assert_eq!(gel_range(1.2), None, "only the five rows of the table");

    let top = lane_of(&[20_000, 1_000], 2.0);
    assert!(top[0].clipped && top[0].y == 0.0, "20 kb on a 2 % gel sits in the well: {:?}", top[0]);
    assert!(!top[1].clipped);
    let bottom = lane_of(&[100, 5_000], 0.5);
    assert_eq!(bottom[0].length, 5_000);
    assert!(bottom[1].clipped && bottom[1].y == 1.0, "100 bp on a 0.5 % gel runs off: {:?}", bottom[1]);
    // the ends of the range are resolved, not clipped, and sit at the ends of the gel
    let edge = lane_of(&[10_000, 500], 1.0);
    assert!(edge.iter().all(|b| !b.clipped), "{edge:?}");
    assert!((edge[0].y - 0.0).abs() < 1e-12 && (edge[1].y - 1.0).abs() < 1e-12, "{edge:?}");
}

#[test]
fn mass_follows_length() {
    let bands = lane_of(&[5_000, 500], 1.0);
    assert!((bands[0].mass / bands[1].mass - 10.0).abs() < 1e-9, "{bands:?}");
    assert!((bands[0].mass - 1.0).abs() < 1e-12, "the brightest band of a lane is 1: {bands:?}");
}

#[test]
fn equal_lengths_are_one_band_with_more_copies() {
    let bands = lane_of(&[1_000, 1_000, 2_000], 1.0);
    assert_eq!(bands.len(), 2, "{bands:?}");
    // 2 x 1000 bp weighs the same as 1 x 2000 bp
    assert!((bands[0].mass - bands[1].mass).abs() < 1e-12, "{bands:?}");
}

#[test]
fn migration_is_logarithmic_in_length() {
    // doublings are equally spaced on any log scale and not on a linear one
    let b = lane_of(&[1_000, 2_000, 4_000], 1.0);
    assert!(((b[2].y - b[1].y) - (b[1].y - b[0].y)).abs() < 1e-9, "{b:?}");
    // the geometric mean of 500 and 10 000 bp, sqrt(5 000 000) = 2236, is the middle of the gel
    let mid = lane_of(&[2_236], 1.0);
    assert!((mid[0].y - 0.5).abs() < 1e-3, "{mid:?}");
}

#[test]
fn the_ladders_are_the_documented_lists_with_distinct_positions() {
    let kb: Vec<usize> = (1..=10).map(|k| k * 1_000).collect();
    let hundred: Vec<usize> = (1..=10).map(|k| k * 100).collect();
    for (ladder, percent, want) in [(Ladder::OneKb, 1.0, kb), (Ladder::HundredBp, 2.0, hundred)] {
        let lanes = gel(&[sample("s", &[1_000])], percent, ladder).expect("a gel");
        assert_eq!(lanes.len(), 2, "the ladder and the sample");
        assert_eq!(lanes[0].name, "Ladder");
        let rungs = &lanes[0].bands;
        let mut lengths: Vec<usize> = rungs.iter().map(|b| b.length).collect();
        lengths.reverse();
        assert_eq!(lengths, want, "longest first on the gel");
        for pair in rungs.windows(2) {
            assert!(pair[0].y < pair[1].y, "{pair:?}");
        }
        assert!(rungs.iter().all(|b| !b.clipped), "a ladder is made for its gel: {rungs:?}");
    }
}

#[test]
fn nothing_to_draw_is_an_error_not_a_panic() {
    assert!(matches!(gel(&[], 1.0, Ladder::OneKb), Err(BioError::BadGel(_))));
    assert!(matches!(gel(&[sample("s", &[0, 100])], 1.0, Ladder::None), Err(BioError::BadGel(_))), "a zero length");
    for percent in [0.0, -1.0, 100.0, 1.2, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(matches!(gel(&[sample("s", &[100])], percent, Ladder::None), Err(BioError::BadGel(_))), "{percent}");
    }
    // a lane with no bands is a lane
    let lanes = gel(&[sample("empty", &[])], 1.0, Ladder::None).expect("an empty lane is a lane");
    assert!(lanes[0].bands.is_empty());
}

#[test]
fn no_band_is_ever_not_a_number() {
    let huge = [usize::MAX, 1, 2, 30_000, 49, 51];
    for percent in [0.5, 0.8, 1.0, 1.5, 2.0] {
        for b in lane_of(&huge, percent) {
            assert!(b.y.is_finite() && b.mass.is_finite() && (0.0..=1.0).contains(&b.y) && (0.0..=1.0).contains(&b.mass), "{percent}: {b:?}");
        }
    }
}

#[test]
fn too_many_bands_is_an_error() {
    let many: Vec<usize> = (1..=bench_bio::MAX_GEL_BANDS + 1).collect();
    assert!(matches!(gel(&[sample("s", &many)], 1.0, Ladder::None), Err(BioError::BadGel(_))));
}
