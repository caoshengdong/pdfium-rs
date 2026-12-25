//! Compares transforms with the results of the C library that PDFium carries
//! (third_party/lcms), called the way PDFium's `IccTransform` does.
//!
//! The profiles in `resources` have been written by that library, for these
//! tests. `resources/checksums.txt` has a line for each of them:
//!
//! - its name,
//! - the checksum of the colours that come out, or `none` if the library makes
//!   no transform,
//! - how many of [`DAMAGED`] damaged versions of it are still taken,
//! - the checksum of which these are and of what comes out of them.
//!
//! `system_checksums.txt` has the checksums of profiles that macOS has, which
//! are read in place: the checksum of the file, that of the colours, the path.
//!
//! Both were recorded on macOS (arm64), with the library built by clang without
//! contraction of floating point operations (`-ffp-contract=off`). Powers and
//! logarithms come from the system's mathematical library, here as there, so
//! that another system may round one of these colours differently.

mod support;

use lcms::{ColorSpace, Intent, Profile, Transform, channels_of};
use support::{CHECKSUM_START, checksum, colours, damaged, lab_colours};

/// The number of damaged versions of each profile.
const DAMAGED: u64 = 100;

/// The colours that come out of the transform from a profile to sRGB, with
/// one input colour out of `step`.
fn transform(profile: &[u8], step: usize) -> Option<Vec<u8>> {
    let profile = Profile::open_from_mem(profile)?;
    let srgb = Profile::create_srgb()?;
    let channels = channels_of(profile.color_space());
    if ![1, 3, 4].contains(&channels) {
        return None;
    }
    if profile.color_space() == ColorSpace::LAB {
        let transform = Transform::new_lab_float(&profile, &srgb, Intent::Perceptual)?;
        let input: Vec<_> = lab_colours().into_iter().step_by(step).collect();
        let mut output = vec![[0; 3]; input.len()];
        transform.do_transform_lab(&input, &mut output);
        return Some(output.as_flattened().to_vec());
    }
    let transform = Transform::new(&profile, channels, &srgb, Intent::Perceptual)?;
    let channels = channels as usize;
    let input = colours(channels);
    let input: Vec<u8> = input
        .chunks(channels)
        .step_by(step)
        .flatten()
        .copied()
        .collect();
    let mut output = vec![0; input.len() / channels * 3];
    transform.do_transform(&input, &mut output);
    Some(output)
}

fn resource(name: &str) -> Vec<u8> {
    let path = format!("{}/tests/resources/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read(path).unwrap()
}

/// What `checksums.txt` has after the name.
fn line(profile: &[u8]) -> String {
    let result = match transform(profile, 1) {
        Some(output) => format!("{:016x}", checksum(CHECKSUM_START, &output)),
        None => "none".to_string(),
    };
    let (mut taken, mut state) = (0, CHECKSUM_START);
    for seed in 0..DAMAGED {
        match transform(&damaged(profile, seed), 101) {
            Some(output) => {
                taken += 1;
                state = checksum(checksum(state, &[1]), &output);
            }
            None => state = checksum(state, &[0]),
        }
    }
    format!("{result} {taken} {state:016x}")
}

#[test]
fn generated_profiles() {
    let checksums = String::from_utf8(resource("checksums.txt")).unwrap();
    let mut count = 0;
    for expected in checksums.lines() {
        let (name, expected) = expected.split_once(' ').unwrap();
        assert_eq!(line(&resource(name)), expected, "{name}");
        count += 1;
    }
    assert_eq!(count, 33);
}

/// Passes over profiles that are not there or not the same as those the
/// checksums were made with.
#[test]
fn system_profiles() {
    let checksums = String::from_utf8(resource("system_checksums.txt")).unwrap();
    for expected in checksums.lines() {
        let mut fields = expected.splitn(3, ' ');
        let mut field = || fields.next().unwrap();
        let (file, expected, path) = (field(), field(), field());
        let Ok(profile) = std::fs::read(path) else {
            continue;
        };
        if format!("{:016x}", checksum(CHECKSUM_START, &profile)) != file {
            continue;
        }
        let output = transform(&profile, 1).unwrap();
        let output = format!("{:016x}", checksum(CHECKSUM_START, &output));
        assert_eq!(output, expected, "{path}");
    }
}
