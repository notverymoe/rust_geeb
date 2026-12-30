//! Uploads textures to a real device, and reads them back.
//!
//! These need a GPU. Where no adapter can be opened, as on a machine with
//! no Vulkan driver, each says so on stderr and passes without checking
//! anything.

#![cfg(not(all(target_family = "wasm", target_os = "unknown")))]

use super::*;

/// The test's device and queue, or `None` without a usable adapter. BC is on
/// if the adapter has it.
pub(crate) fn gpu() -> Option<(wgpu::Device, wgpu::Queue)> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
        eprintln!("no GPU adapter; skipping");
        return None;
    };
    let descriptor = wgpu::DeviceDescriptor {
        required_limits: wgpu::Limits::defaults(),
        required_features: adapter.features() & wgpu::Features::TEXTURE_COMPRESSION_BC,
        ..Default::default()
    };
    let gpu = pollster::block_on(adapter.request_device(&descriptor)).ok();
    match &gpu {
        Some(_) => eprintln!("on {}", adapter.get_info().name),
        None => eprintln!("no GPU device; skipping"),
    }
    gpu
}

/// Copies one mip level back from the GPU, without padding between rows.
pub(crate) fn read_level(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    mip_level: u32,
) -> Vec<u8> {
    let format = texture.format();
    let size = texture.size().mip_level_size(mip_level, texture.dimension()).physical_size(format);
    let (block_width, block_height) = format.block_dimensions();
    let row = size.width / block_width * format.block_copy_size(None).expect("a colour format");
    let rows = size.height / block_height;
    let padded = row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(padded * rows * size.depth_or_array_layers),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo { mip_level, ..texture.as_image_copy() },
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(padded), rows_per_image: Some(rows) },
        },
        size,
    );
    queue.submit([encoder.finish()]);
    buffer.slice(..).map_async(wgpu::MapMode::Read, |result| result.expect("the readback maps"));
    device.poll(wgpu::PollType::wait_indefinitely()).expect("the device is polled");
    let data = buffer.slice(..).get_mapped_range().expect("the buffer is mapped");
    data.chunks(padded as usize).flat_map(|padded| &padded[..row as usize]).copied().collect()
}

/// Returns a texture with two mip levels, and enough different bytes to fill
/// them.
pub(crate) fn texture(
    dimension: wgpu::TextureDimension,
    format: wgpu::TextureFormat,
    [width, height, layers]: [u32; 3],
) -> (wgpu::TextureDescriptor<'static>, Vec<u8>) {
    let descriptor = wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d { width, height, depth_or_array_layers: layers },
        mip_level_count: if dimension == wgpu::TextureDimension::D1 { 1 } else { 2 },
        sample_count: 1,
        dimension,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: None,
    };
    let Err(TextureUploadError::DataLength { all_levels, .. }) = Layout::new(&descriptor, usize::MAX) else {
        panic!("no texture is that large");
    };
    let data = (0..all_levels).map(|index| (index * 7 + index / 251) as u8).collect();
    (descriptor, data)
}

#[test]
fn a_texture_holds_what_was_uploaded_however_it_was_split() {
    let Some((device, queue)) = gpu() else { return };
    let (d1, d2, d3) = (wgpu::TextureDimension::D1, wgpu::TextureDimension::D2, wgpu::TextureDimension::D3);
    let mut textures = vec![
        texture(d2, wgpu::TextureFormat::Rgba8Unorm, [36, 20, 3]),
        texture(d2, wgpu::TextureFormat::R8Unorm, [7, 5, 1]),
        texture(d3, wgpu::TextureFormat::Rgba16Float, [8, 6, 4]),
        texture(d1, wgpu::TextureFormat::Rgba8Unorm, [100, 1, 1]),
    ];
    if device.features().contains(wgpu::Features::TEXTURE_COMPRESSION_BC) {
        textures.push(texture(d2, wgpu::TextureFormat::Bc7RgbaUnorm, [32, 20, 6]));
    }

    for (descriptor, data) in textures {
        for max_bytes in [0, 300, usize::MAX] {
            let mut upload = TextureUpload::new(&device, &descriptor, data.clone()).expect("the data fits");
            let texture = std::iter::repeat_with(|| upload.write_next(&queue, max_bytes)).find_map(|texture| texture);
            let texture = texture.expect("it goes on until it's finished");
            let levels = 0..texture.mip_level_count();
            let found: Vec<u8> = levels.flat_map(|level| read_level(&device, &queue, &texture, level)).collect();
            assert!(found == data, "{:?} {:?} at {max_bytes} bytes", descriptor.format, descriptor.size);
        }
    }
}

#[test]
fn memory_is_given_back_as_it_goes() {
    let Some((device, queue)) = gpu() else { return };
    let (descriptor, data) = texture(wgpu::TextureDimension::D2, wgpu::TextureFormat::Rgba8Unorm, [256, 256, 1]);
    let mut upload = TextureUpload::new(&device, &descriptor, data).expect("the data fits");
    while upload.write_next(&queue, 32 * 1024).is_none() {
        assert!(upload.data.capacity() < upload.bytes_left() + 4096, "{}", upload.data.capacity());
    }
    assert_eq!((upload.data.capacity(), upload.bytes_left()), (0, 0));
}

#[test]
fn a_view_is_of_the_levels_that_are_there() {
    let Some((device, queue)) = gpu() else { return };
    let (descriptor, data) = texture(wgpu::TextureDimension::D2, wgpu::TextureFormat::Rgba8Unorm, [16, 16, 6]);
    let cube = Some(wgpu::TextureViewDimension::Cube);
    let descriptor = wgpu::TextureDescriptor { texture_binding_view_dimension: cube, ..descriptor };
    let mut upload = TextureUpload::new(&device, &descriptor, data).expect("the data fits");
    assert!(upload.ready_view().is_none() && !upload.is_finished());

    // Exactly the smaller level.
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    assert!(upload.write_next(&queue, 8 * 8 * 4 * 6).is_none());
    assert_eq!(upload.ready_levels(), 1..2);
    // wgpu's views don't say which levels they're of, but a shader would read
    // zeros from the ones that aren't there.
    let levels =
        |upload: &TextureUpload| upload.ready_view_descriptor().map(|view| (view.base_mip_level, view.mip_level_count));
    assert_eq!(levels(&upload), Some((1, Some(1))));
    let view = upload.ready_view().expect("the smaller level is there");

    // Only a cubemap's view can be bound as one.
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: None,
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::Cube,
                multisampled: false,
            },
            count: None,
        }],
    });
    let _group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &layout,
        entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) }],
    });
    assert_eq!(pollster::block_on(scope.pop()).map(|error| error.to_string()), None);

    assert!(upload.write_next(&queue, usize::MAX).is_some() && upload.is_finished());
    assert_eq!((upload.ready_levels(), levels(&upload)), (0..2, Some((0, Some(2)))));
    assert!(upload.write_next(&queue, 0).is_some(), "it's still finished");
}

/// Splits a texture's data, as [`texture`] gives it, into its two levels.
fn split(descriptor: &wgpu::TextureDescriptor<'_>, data: &[u8]) -> [Vec<u8>; 2] {
    let layout = Layout::new(descriptor, data.len()).expect("the data fits");
    let small = layout.level_before(data.len()).expect("there are two levels");
    [data[..small].to_vec(), data[small..].to_vec()]
}

#[test]
fn later_levels_go_in_once_theyre_sent() {
    let Some((device, queue)) = gpu() else { return };
    for size in [[36, 20, 3], [7, 5, 1]] {
        let (descriptor, data) = texture(wgpu::TextureDimension::D2, wgpu::TextureFormat::Rgba8Unorm, size);
        let [large, small] = split(&descriptor, &data);
        for max_bytes in [0, 300, usize::MAX] {
            let (sender, later) = level_channel();
            let mut upload =
                TextureUpload::with_later_levels(&device, &descriptor, small.clone(), later).expect("fits");
            assert_eq!(upload.bytes_left(), small.len());
            while upload.bytes_left() > 0 {
                assert!(upload.write_next(&queue, max_bytes).is_none());
            }
            // It waits, however often it's asked.
            assert!(upload.write_next(&queue, max_bytes).is_none() && !upload.is_finished() && !upload.is_stopped());
            assert_eq!(upload.ready_levels(), 1..2);

            assert!(sender.send(large.clone()));
            let texture = (0..10_000).find_map(|_| upload.write_next(&queue, max_bytes)).expect("it finishes");
            assert!(upload.is_finished() && !upload.is_stopped());
            let found: Vec<u8> = (0..2).flat_map(|level| read_level(&device, &queue, &texture, level)).collect();
            assert!(found == data, "{size:?} at {max_bytes} bytes");
        }
    }
}

#[test]
fn a_level_thats_early_waits_for_the_ones_before_it() {
    let Some((device, queue)) = gpu() else { return };
    let (descriptor, data) = texture(wgpu::TextureDimension::D2, wgpu::TextureFormat::Rgba8Unorm, [36, 20, 3]);
    let [large, small] = split(&descriptor, &data);
    for max_bytes in [0, 300, usize::MAX] {
        let (sender, later) = level_channel();
        assert!(sender.send(large.clone()));
        let mut upload = TextureUpload::with_later_levels(&device, &descriptor, small.clone(), later).expect("fits");
        assert_eq!(upload.bytes_left(), data.len(), "it's in memory as well");
        let texture = (0..10_000).find_map(|_| upload.write_next(&queue, max_bytes)).expect("it finishes");
        let found: Vec<u8> = (0..2).flat_map(|level| read_level(&device, &queue, &texture, level)).collect();
        assert!(found == data, "at {max_bytes} bytes");
        assert_eq!(upload.bytes_left(), 0);
    }
}

#[test]
fn a_channel_can_be_emptied_without_an_upload() {
    let (sender, later) = level_channel();
    assert!(sender.send(vec![1, 2]) && sender.send(vec![3]));
    assert_eq!(later.into_levels(), [vec![1, 2], vec![3]]);
}

#[test]
fn a_load_that_stops_leaves_the_levels_there_are() {
    let Some((device, queue)) = gpu() else { return };
    let (descriptor, data) = texture(wgpu::TextureDimension::D2, wgpu::TextureFormat::Rgba8Unorm, [16, 16, 1]);
    let [large, small] = split(&descriptor, &data);
    let (sender, later) = level_channel();
    let mut upload = TextureUpload::with_later_levels(&device, &descriptor, small, later).expect("the data fits");
    drop(sender);
    assert!(!upload.is_stopped(), "it still has something to upload");
    assert!(upload.write_next(&queue, usize::MAX).is_none());
    assert!(upload.is_stopped() && !upload.is_finished() && upload.ready_view().is_some());

    // The other way round, the sender finds out.
    let (sender, later) = level_channel();
    assert!(sender.is_wanted());
    drop(later);
    assert!(!sender.is_wanted() && !sender.send(large));
}

#[test]
fn a_base_has_to_be_whole_levels_from_the_smallest() {
    let (descriptor, data) = texture(wgpu::TextureDimension::D2, wgpu::TextureFormat::Rgba8Unorm, [16, 16, 1]);
    let [large, small] = split(&descriptor, &data);
    let start = |length| Layout::ending_with(&descriptor, length).map(|(_, start)| start);
    assert_eq!(start(small.len()), Ok(large.len()));
    assert_eq!(start(data.len()), Ok(0));
    for length in [0, small.len() - 1, large.len(), data.len() + 1] {
        assert_eq!(start(length), Err(TextureUploadError::BaseLength { found: length, levels: 2 }));
    }
}
