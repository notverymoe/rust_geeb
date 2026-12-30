use super::*;
use crate::upload::{
    level_channel,
    tests::{gpu, read_level, texture},
};

const SECOND: Duration = Duration::from_secs(1);

/// A rate of `bytes_per_second`, for frames of up to a second.
const fn rate(bytes_per_second: u64, write_overhead: u32) -> UploadRate {
    UploadRate { bytes_per_second, write_overhead, max_dt: SECOND }
}

/// An upload of a square texture with two levels, of 4 bytes a pixel,
/// and the data it holds.
fn upload(device: &wgpu::Device, side: u32) -> (TextureUpload, Vec<u8>) {
    let (descriptor, data) = texture(wgpu::TextureDimension::D2, wgpu::TextureFormat::Rgba8Unorm, [side, side, 1]);
    (TextureUpload::new(device, &descriptor, data.clone()).expect("the data fits"), data)
}

#[test]
fn a_budget_follows_the_frame_up_to_the_longest() {
    let rate = UploadRate { bytes_per_second: 1000, write_overhead: 0, max_dt: Duration::from_millis(50) };
    for (millis, bytes) in [(0, 0), (5, 5), (50, 50), (1000, 50)] {
        assert_eq!(rate.budget(Duration::from_millis(millis), &mut 0), bytes, "{millis} ms");
    }
}

#[test]
fn the_default_rate_is_what_it_says_and_can_be_changed() {
    assert_eq!(UploadRate::default().bytes_per_second, 480 * 1024 * 1024);

    let Some((device, queue)) = gpu() else { return };
    let mut uploads = TextureUploadQueue::new(rate(0, 0));
    uploads.push((), 0, upload(&device, 8).0);
    assert!(uploads.write_next(&queue, SECOND).is_empty());
    uploads.set_rate(rate(u64::MAX, 0));
    assert!(uploads.write_next(&queue, SECOND)[0].is_finished);
}

#[test]
fn frames_too_short_for_a_byte_still_add_up() {
    let (rate, frame) = (rate(100, 0), Duration::from_nanos(5_555_555));
    let mut remainder = 0;
    let bytes: u64 = (0..1800).map(|_| rate.budget(frame, &mut remainder)).sum();
    assert_eq!(bytes, 999, "ten seconds, less the billionths a frame is short of a 180th");

    let Some((device, queue)) = gpu() else { return };
    let mut uploads = TextureUploadQueue::new(rate);
    for key in 0..5 {
        uploads.push(key, 0, upload(&device, 4).0);
    }
    for _ in 0..1800 {
        uploads.write_next(&queue, frame);
    }
    assert!(uploads.is_empty(), "{} of 400 bytes left", uploads.bytes_left());
}

#[test]
fn every_texture_is_blurry_before_any_is_sharp() {
    let Some((device, queue)) = gpu() else { return };
    let mut uploads = TextureUploadQueue::new(rate(1024, 0));
    let sides = [64, 16, 32, 16];
    for (key, side) in sides.into_iter().enumerate() {
        // The last goes ahead of the other of its size.
        uploads.push(key, i32::from(key == 3), upload(&device, side).0);
    }

    let mut seen = Vec::new();
    while !uploads.is_empty() {
        for ready in uploads.write_next(&queue, SECOND) {
            assert_eq!(ready.levels.start == 0, ready.is_finished);
            assert_eq!(ready.texture.width(), sides[ready.key]);
            seen.push((ready.key, ready.levels.start));
        }
        assert!(seen.len() < 9, "each level is given once: {seen:?}");
    }
    let blurry = seen.iter().rposition(|&(key, level)| level == 1 && key != 1 && key != 3);
    let sharp = seen.iter().position(|&(key, level)| level == 0 && sides[key] > 16);
    assert!(blurry < sharp, "{seen:?}");
    assert_eq!(seen.last(), Some(&(0, 0)), "the largest is last: {seen:?}");
}

#[test]
fn equals_go_by_priority_then_by_order() {
    let Some((device, queue)) = gpu() else { return };
    // A frame has room for one of the smaller levels, of 64 bytes.
    let mut uploads = TextureUploadQueue::new(rate(64, 0));
    for (key, priority) in [("first", 0), ("second", 0), ("urgent", 5), ("last", -1)] {
        uploads.push(key, priority, upload(&device, 8).0);
    }
    let mut order = Vec::new();
    while order.len() < 4 {
        order.extend(uploads.write_next(&queue, SECOND).into_iter().map(|ready| ready.key));
    }
    assert_eq!(order, ["urgent", "first", "second", "last"]);
}

/// An upload of a square R8 texture with every mip level, or only its
/// largest.
fn grey(device: &wgpu::Device, side: u32, has_mips: bool) -> TextureUpload {
    let mip_level_count = if has_mips { side.ilog2() + 1 } else { 1 };
    let descriptor = wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d { width: side, height: side, depth_or_array_layers: 1 },
        mip_level_count,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::R8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
        texture_binding_view_dimension: None,
    };
    let bytes = (0..mip_level_count).map(|level| (side >> level).pow(2) as usize).sum::<usize>();
    TextureUpload::new(device, &descriptor, vec![0; bytes]).expect("the data fits")
}

#[test]
fn every_texture_gets_its_base_before_any_goes_past_it() {
    let Some((device, queue)) = gpu() else { return };
    // A row at a time of the largest, so its level is left part-way.
    let mut uploads = TextureUploadQueue::new(rate(100_000, 0));
    uploads.push("low", 0, grey(&device, 1024, true));
    uploads.push("high", 1, grey(&device, 2048, true));
    let mut seen = Vec::new();
    let mut frames = 0;
    while !uploads.is_empty() {
        let ready = uploads.write_next(&queue, SECOND);
        seen.extend(ready.into_iter().map(|ready| (ready.key, ready.texture.width() >> ready.levels.start)));
        frames += 1;
        if frames == 8 {
            assert!(seen.contains(&("high", 512)), "the base takes 7 frames: {seen:?}");
            uploads.push("late", -1, grey(&device, 1024, true));
            uploads.push("no mips", -1, grey(&device, 1024, false));
        }
    }
    let at = |key, side| seen.iter().position(|&level| level == (key, side)).expect("it was given");
    assert!(at("late", 512) < at("high", 1024) && at("no mips", 1024) < at("high", 1024), "{seen:?}");
    // Past the base, the higher priority goes first though it has more.
    assert!(at("high", 2048) < at("low", 1024) && at("low", 1024) < at("late", 1024), "{seen:?}");
}

#[test]
fn a_texture_waits_for_its_larger_levels_without_holding_up_others() {
    let Some((device, queue)) = gpu() else { return };
    let loading = |side: u32| {
        let descriptor = wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: side, height: side, depth_or_array_layers: 1 },
            mip_level_count: 3,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        };
        let base = vec![0; (side as usize / 4).pow(2)];
        let (sender, later) = level_channel();
        (sender, TextureUpload::with_later_levels(&device, &descriptor, base, later).expect("the data fits"))
    };
    let (sender, large) = loading(2048);
    let (failing, failed) = loading(2048);
    let mut uploads = TextureUploadQueue::new(rate(u64::MAX, 0));
    assert!(uploads.has_bases(), "there's nothing to wait for");
    uploads.push("large", 0, large);
    uploads.push("failed", 0, failed);
    assert!(!uploads.has_bases());
    assert_eq!(uploads.write_next(&queue, SECOND).len(), 2);
    assert!(uploads.has_bases() && uploads.bytes_left() == 0 && uploads.len() == 2);

    // Neither has anything new, and one never will.
    drop(failing);
    assert!(uploads.write_next(&queue, SECOND).is_empty());
    assert_eq!(uploads.len(), 1);

    // Another goes past the one that waits, and both levels are taken in one call.
    uploads.push("small", 0, grey(&device, 256, true));
    assert!(!uploads.has_bases());
    assert!(sender.send(vec![0; 1024 * 1024]) && sender.send(vec![0; 2048 * 2048]));
    let ready = uploads.write_next(&queue, SECOND);
    assert!(ready.iter().all(|ready| ready.is_finished) && ready.len() == 2 && uploads.is_empty());
}

#[test]
fn it_keeps_to_the_rate_whatever_the_frames() {
    let Some((device, queue)) = gpu() else { return };
    // Rows of 256 bytes, against frames of 10 to 1000.
    for frame in [10, 100, 1000] {
        let mut uploads = TextureUploadQueue::new(rate(frame, 40));
        uploads.push((), 0, upload(&device, 64).0);
        let total = uploads.bytes_left() as u64;
        let mut frames = 0;
        while !uploads.is_empty() {
            uploads.write_next(&queue, SECOND);
            frames += 1;
            let sent = total - uploads.bytes_left() as u64;
            assert!(sent <= frames * frame + 256, "{sent} bytes after {frames} frames of {frame}");
        }
    }
}

#[test]
fn what_a_frame_has_left_goes_to_the_next() {
    let Some((device, queue)) = gpu() else { return };
    // Rows are 256 and 128 bytes, neither of which goes into 350.
    let mut uploads = TextureUploadQueue::new(rate(350, 0));
    uploads.push((), 0, upload(&device, 64).0);
    let total = uploads.bytes_left();
    let mut frames = 0;
    while !uploads.is_empty() {
        uploads.write_next(&queue, SECOND);
        frames += 1;
    }
    assert_eq!(frames, total.div_ceil(350));
}

#[test]
fn a_rate_below_the_overhead_isnt_spent_on_it() {
    let Some((device, queue)) = gpu() else { return };
    let mut uploads = TextureUploadQueue::new(rate(1000, 10_000));
    uploads.push((), 0, upload(&device, 64).0);
    let mut frames = 0;
    while !uploads.is_empty() {
        uploads.write_next(&queue, SECOND);
        frames += 1;
    }
    // The bytes alone take 21, and a write for each row would take 960.
    assert!(frames < 80, "{frames} frames");
}

#[test]
fn a_small_write_uses_its_overhead_up() {
    let Some((device, queue)) = gpu() else { return };
    let mut uploads = TextureUploadQueue::new(rate(3000, 1000));
    for key in 0..10 {
        uploads.push(key, 0, upload(&device, 4).0);
    }
    // Two levels of 16 bytes come to 2032 with their overheads, which
    // leaves less than a third one's.
    assert_eq!(uploads.write_next(&queue, SECOND).len(), 2);
}

#[test]
fn textures_hold_their_data_and_leave_when_finished_or_dropped() {
    let Some((device, queue)) = gpu() else { return };
    let mut uploads = TextureUploadQueue::new(rate(u64::MAX, 0));
    let mut expected = Vec::new();
    for (key, side) in [36, 7, 20].into_iter().enumerate() {
        let (upload, data) = upload(&device, side);
        uploads.push(key, 0, upload);
        expected.push(data);
    }
    uploads.retain(|&key| key != 1);
    assert_eq!((uploads.len(), uploads.bytes_left()), (2, expected[0].len() + expected[2].len()));

    assert!(uploads.write_next(&queue, Duration::ZERO).is_empty(), "no time, no budget");
    let ready = uploads.write_next(&queue, SECOND);
    assert!(uploads.is_empty() && uploads.write_next(&queue, SECOND).is_empty());
    assert_eq!(ready.iter().map(|ready| ready.key).collect::<Vec<_>>(), [0, 2]);
    for ready in ready {
        assert!(ready.is_finished && ready.levels == (0..2));
        let found: Vec<u8> = (0..2).flat_map(|level| read_level(&device, &queue, &ready.texture, level)).collect();
        assert!(found == expected[ready.key], "texture {}", ready.key);
    }
}
