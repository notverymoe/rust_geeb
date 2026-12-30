//! Trash piles on the GPU: their render meshes for the G-buffer pass, their
//! fields baked into a 3D texture for the shadow test in `fs_shade`, and
//! each light's list of the piles it can be shadowed by.
//!
//! # The baked field
//!
//! A 3D texture is a block of *voxels*, values on a regular 3D grid, as a
//! 2D texture is a grid of texels. Reading one between voxels, the GPU's
//! *trilinear filtering* blends the eight voxels around the point by how
//! near each is, so a smooth field sampled on a grid reads back smooth, in
//! one fetch. Rendering into a 3D texture works a slice at a time: each
//! slice is a 2D layer, drawn as a render target. An *atlas* packs many
//! small textures into one large one, so every pile's field is bound
//! together and the shader picks its slot by offset.
//!
//! Each pile's field is baked into its own slot of one 3D texture, the
//! atlas: `R16Float`, which every device can render to and filter. A slot
//! is up to `SLOT` voxels over the pile's grown bounds, its voxel size
//! fitted to them but no finer than `MIN_VOXEL`. The GPU bakes a changed
//! pile at the start of the next frame, a render pass per slice of its
//! slot ([`Piles::bake`]), evaluating the field over every sphere, as the
//! CPU's [`Pile::field`] does. The test then marches it, one trilinear
//! fetch a step, from where the segment to the light enters the pile's
//! bounds to where it leaves.
//!
//! Baking spends a fraction of a millisecond whenever a pile changes, so
//! that a step costs one fetch rather than a pass over the pile's spheres.
//!
//! # Buffers
//!
//! The storage buffers have fixed capacities, so the light bind groups that
//! hold them never need rebuilding: `MAX_PILES` piles of up to
//! `PILE_CAPACITY` spheres, each pile in its own range of the sphere
//! buffer, which only the bake reads.

use std::cell::{Cell, RefCell};

use crate::geometry::surface::Vertex;
use crate::lights::PointLight;
use crate::piles::Pile;
use geeb::wgpu;
use glam::DVec3;

/// The most piles a scene can have.
pub(crate) const MAX_PILES: usize = 16;

/// The most spheres a pile can have; a ball landing by a full one starts
/// another.
pub(crate) const PILE_CAPACITY: usize = 256;

/// Bytes of `Pile` in `deferred.wgsl`: two `vec4<f32>`, four `u32`, then
/// three `vec4<f32>`.
const HEADER_SIZE: u64 = 96;

/// A pile's slot in the atlas, in voxels.
const SLOT: [u32; 3] = [96, 96, 48];

/// Slots across and down the atlas; its depth is one slot's.
const SLOTS_ACROSS: u32 = 4;

/// The atlas's size in voxels: `MAX_PILES` slots, `SLOTS_ACROSS` a row.
const ATLAS: [u32; 3] = [SLOT[0] * SLOTS_ACROSS, SLOT[1] * SLOTS_ACROSS, SLOT[2]];

/// The finest voxel, in metres.
const MIN_VOXEL: f64 = 0.03;

/// The atlas's format: half floats keep about three significant digits, a
/// tenth of a millimetre near the surface.
pub(super) const ATLAS_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R16Float;

/// The half-resolution pile shadow mask: visibility, then the depth it was
/// found at, for the upsampling to pick by.
pub(super) const MASK_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rg32Float;

/// Bytes per sphere: centre and radius.
const SPHERE_SIZE: u64 = 16;

/// How far past its solids a pile's bounds are grown, as a multiple of the
/// blend radius: past the fillets, which reach out about `k`, so the
/// baked slot holds the whole surface and a little room outside it.
const GROWTH: f64 = 1.25;

/// How far a light must stay outside a pile for the pile to shadow it, in
/// metres: more than the baked field's error, about half a voxel, so the
/// light isn't inside the surface the test sees, and the march's hit
/// distance with it.
const LIGHT_SKIN: f64 = 0.05;

/// One pile's render mesh.
struct Mesh {
    buffer: wgpu::Buffer,
    /// Vertices drawn, from the start.
    len: u32,
}

/// Every pile as the GPU holds it.
pub(super) struct Piles {
    pub(super) spheres: wgpu::Buffer,
    pub(super) headers: wgpu::Buffer,
    /// Every light's pile list, one after another; each light's uniform
    /// says where its own starts and how long it is.
    pub(super) lists: wgpu::Buffer,
    meshes: Vec<Mesh>,
    /// Per pile, its grown bounds, or `None` for an empty pile, for building
    /// the light lists.
    bounds: Vec<Option<(DVec3, DVec3)>>,
    /// Per pile, the pile as last written, for the field at each light.
    models: Vec<Pile>,
    /// Per light, where its list starts and how long it is, as built at the
    /// start of the frame.
    ranges: RefCell<Vec<[u32; 2]>>,
    /// The baked fields, and how the test reads them.
    pub(super) atlas_view: wgpu::TextureView,
    pub(super) sampler: wgpu::Sampler,
    /// Per pile, its slot's base and the voxels of it its field fills.
    slots: Vec<([u32; 3], [u32; 3])>,
    /// Per pile, whether its field needs baking.
    dirty: Vec<Cell<bool>>,
}

impl Piles {
    /// Room for `MAX_PILES` piles, and a list for each of `lights` lights.
    pub(super) fn new(device: &wgpu::Device, lights: usize) -> Self {
        let atlas = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("pile fields"),
            size: wgpu::Extent3d { width: ATLAS[0], height: ATLAS[1], depth_or_array_layers: ATLAS[2] },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D3,
            format: ATLAS_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let atlas_view = atlas.create_view(&wgpu::TextureViewDescriptor::default());
        // Trilinear, and clamped, though the test clamps to each slot itself.
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("pile fields"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let storage = |label, size| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        Self {
            spheres: storage("pile spheres", (MAX_PILES * PILE_CAPACITY) as u64 * SPHERE_SIZE),
            headers: storage("pile headers", MAX_PILES as u64 * HEADER_SIZE),
            lists: storage("pile lists", (lights.max(1) * MAX_PILES) as u64 * 4),
            meshes: Vec::new(),
            bounds: Vec::new(),
            models: Vec::new(),
            ranges: RefCell::new(vec![[0, 0]; lights]),
            atlas_view,
            sampler,
            slots: Vec::new(),
            dirty: Vec::new(),
        }
    }

    /// Writes pile `index`'s spheres and header, and its render `mesh`,
    /// growing its vertex buffer if the mesh outgrew it, and marks its field
    /// for baking. Piles are written in order the first time.
    ///
    /// # Panics
    ///
    /// Past `MAX_PILES` piles, or `PILE_CAPACITY` spheres in one: the scene's
    /// and the landing's to stay under.
    pub(super) fn write(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        index: usize,
        pile: &Pile,
        mesh: &[Vertex],
    ) {
        assert!(index < MAX_PILES && pile.spheres.len() <= PILE_CAPACITY, "too many piles or spheres");
        let first = index * PILE_CAPACITY;
        let spheres: Vec<u8> =
            pile.spheres.iter().flat_map(|sphere| sphere.as_vec4().to_array()).flat_map(f32::to_ne_bytes).collect();
        if !spheres.is_empty() {
            queue.write_buffer(&self.spheres, first as u64 * SPHERE_SIZE, &spheres);
        }

        // The header: the grown bounds, with the blend radius and the mesh's
        // error in their padding, then the pile's range of spheres.
        let bounds = pile.bounds(pile.k * GROWTH);
        let (lo, hi) = bounds.unwrap_or((DVec3::ZERO, DVec3::ZERO));
        let mut header = Vec::with_capacity(HEADER_SIZE as usize);
        for value in [lo.x, lo.y, lo.z, pile.k, hi.x, hi.y, hi.z, pile.surface_eps] {
            header.extend((value as f32).to_ne_bytes());
        }
        for value in [first as u32, pile.spheres.len() as u32, 0, 0] {
            header.extend(value.to_ne_bytes());
        }

        // Then its slot in the atlas: the grown bounds, in voxels of the
        // size that fits them, at the slot's base; then the base, where the
        // sheet stops.
        let base = [(index as u32 % SLOTS_ACROSS) * SLOT[0], (index as u32 / SLOTS_ACROSS) * SLOT[1], 0];
        let extent = hi - lo;
        let voxel = (0..3).map(|axis| extent[axis] / f64::from(SLOT[axis])).fold(MIN_VOXEL, f64::max);
        let dims: [u32; 3] = std::array::from_fn(|axis| ((extent[axis] / voxel).ceil() as u32).clamp(1, SLOT[axis]));
        let place: [f64; 12] = [
            lo.x,
            lo.y,
            lo.z,
            1.0 / voxel,
            base[0].into(),
            base[1].into(),
            base[2].into(),
            0.0,
            dims[0].into(),
            dims[1].into(),
            dims[2].into(),
            pile.base(),
        ];
        for value in place {
            header.extend((value as f32).to_ne_bytes());
        }
        queue.write_buffer(&self.headers, index as u64 * HEADER_SIZE, &header);

        let bytes: Vec<u8> = mesh.iter().flat_map(Vertex::floats).flat_map(f32::to_ne_bytes).collect();
        if index == self.meshes.len() {
            self.meshes.push(Mesh { buffer: vertex_buffer(device, 0), len: 0 });
            self.bounds.push(None);
            self.models.push(pile.clone());
            self.slots.push((base, dims));
            self.dirty.push(Cell::new(true));
        }
        self.slots[index] = (base, dims);
        self.dirty[index].set(!pile.spheres.is_empty());
        let entry = &mut self.meshes[index];
        if (bytes.len() as u64) > entry.buffer.size() {
            // Room for half as many again, so a few landings don't regrow it.
            entry.buffer = vertex_buffer(device, bytes.len() as u64 * 3 / 2);
        }
        if !bytes.is_empty() {
            queue.write_buffer(&entry.buffer, 0, &bytes);
        }
        entry.len = mesh.len() as u32;
        self.bounds[index] = bounds;
        self.models[index] = pile.clone();
    }

    /// Builds every light's list of the piles that can shadow anything it
    /// lights, and writes them. Call once a frame, before the light uniforms
    /// are written: they carry each list's range.
    ///
    /// A pile is listed if its grown bounds meet both the light's box and
    /// the sphere its falloff reaches: a segment from a point the light
    /// reaches to the light lies inside both, as both are convex and hold
    /// the light. Fitting the box to the scene
    /// ([`PointLight::fitted`](crate::lights::PointLight::fitted)) can leave
    /// the light outside it, as when the flashlight is flown out of the room,
    /// but the piles are in the scene, so wherever one blocks the segment is
    /// still in the box. Before fitting, every light here lies in its own box
    /// but the piles scene's lightning, whose box is above the ceiling and
    /// lights nothing.
    ///
    /// A pile the light is inside, or within `LIGHT_SKIN` of, is left out:
    /// every segment from the light would start in it, and the light would
    /// go dark wherever it reaches. Left out, the pile only fails to shadow
    /// that light, which is local and easily missed. Colliders should keep
    /// lights out of piles; this catches whatever gets past them, such as a
    /// ball landing over a lamp.
    pub(super) fn begin(&self, queue: &wgpu::Queue, lights: &[PointLight]) {
        let mut ranges = self.ranges.borrow_mut();
        let mut list: Vec<u32> = Vec::new();
        for (light, range) in lights.iter().zip(ranges.iter_mut()) {
            let start = list.len() as u32;
            for (index, (bounds, pile)) in self.bounds.iter().zip(&self.models).enumerate() {
                if bounds.is_some_and(|bounds| lists_pile(bounds, pile, light)) {
                    list.push(index as u32);
                }
            }
            *range = [start, list.len() as u32 - start];
        }
        if !list.is_empty() {
            let bytes: Vec<u8> = list.iter().flat_map(|i| i.to_ne_bytes()).collect();
            queue.write_buffer(&self.lists, 0, &bytes);
        }
    }

    /// Light `light`'s list range, as `[start, count]`.
    pub(super) fn range(&self, light: usize) -> [u32; 2] {
        self.ranges.borrow().get(light).copied().unwrap_or([0, 0])
    }

    /// Bakes every changed pile's field into its slot of the atlas, or every
    /// pile's with `every_frame`, to time it, with `pipeline`, reading the
    /// spheres and headers through `light_group`, any light's: a render
    /// pass per slice, drawing the slot's rectangle, each timed by
    /// `timestamps`. The pipeline's instance index carries the pile, times
    /// 1024, plus the slice.
    pub(super) fn bake<'a>(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        pipeline: &wgpu::RenderPipeline,
        light_group: &wgpu::BindGroup,
        every_frame: bool,
        timestamps: impl Fn() -> Option<wgpu::RenderPassTimestampWrites<'a>>,
    ) {
        for (index, ((base, dims), dirty)) in self.slots.iter().zip(&self.dirty).enumerate() {
            if !dirty.replace(false) && !every_frame {
                continue;
            }
            for slice in 0..dims[2] {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("bake pile field"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &self.atlas_view,
                        depth_slice: Some(base[2] + slice),
                        resolve_target: None,
                        // Other piles' slots share the slice.
                        ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
                    })],
                    timestamp_writes: timestamps(),
                    ..Default::default()
                });
                pass.set_scissor_rect(base[0], base[1], dims[0], dims[1]);
                pass.set_pipeline(pipeline);
                pass.set_bind_group(1, light_group, &[]);
                let instance = index as u32 * 1024 + slice;
                pass.draw(0..3, instance..instance + 1);
            }
        }
    }

    /// Each pile's mesh, for drawing: its buffer and vertex count.
    pub(super) fn meshes(&self) -> impl Iterator<Item = (&wgpu::Buffer, u32)> {
        self.meshes.iter().filter(|mesh| mesh.len > 0).map(|mesh| (&mesh.buffer, mesh.len))
    }
}

/// What a light's shading reads of the piles besides their buffers, as its
/// group 3: the atlas, its sampler, and the half-resolution shadow mask.
/// The mask pass writes the mask, so it binds the same but for a 1×1
/// stand-in in the mask's place.
pub(super) struct PileShading {
    pub(super) mask: wgpu::TextureView,
    pub(super) shade_group: wgpu::BindGroup,
    pub(super) mask_group: wgpu::BindGroup,
}

impl PileShading {
    /// The layout both groups share.
    pub(super) fn layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
        let texture = |binding, sample_type, view_dimension| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture { sample_type, view_dimension, multisampled: false },
            count: None,
        };
        device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("pile shading layout"),
            entries: &[
                texture(0, wgpu::TextureSampleType::Float { filterable: true }, wgpu::TextureViewDimension::D3),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                texture(2, wgpu::TextureSampleType::Float { filterable: false }, wgpu::TextureViewDimension::D2),
            ],
        })
    }

    /// The mask, half the size of `size` rounded up, and both groups.
    pub(super) fn new(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        piles: &Piles,
        size: wgpu::Extent3d,
    ) -> Self {
        let texture = |label, width, height| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: MASK_FORMAT,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                })
                .create_view(&wgpu::TextureViewDescriptor::default())
        };
        let mask = texture("pile shadow mask", size.width.div_ceil(2), size.height.div_ceil(2));
        let stand_in = texture("pile shadow mask stand-in", 1, 1);
        let group = |label, mask: &wgpu::TextureView| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(label),
                layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&piles.atlas_view),
                    },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&piles.sampler) },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(mask) },
                ],
            })
        };
        Self { shade_group: group("pile shading", &mask), mask_group: group("pile mask pass", &stand_in), mask }
    }
}

/// Whether a light lists a pile with grown `bounds`: if they meet both the
/// light's box and the sphere its falloff reaches, and the light is clear of
/// the pile by `LIGHT_SKIN`.
fn lists_pile((lo, hi): (DVec3, DVec3), pile: &Pile, light: &PointLight) -> bool {
    let reach = light.falloff_radius();
    light.overlaps(lo, hi)
        && light.position.clamp(lo, hi).distance_squared(light.position) <= reach * reach
        && pile.field(light.position) >= LIGHT_SKIN
}

fn vertex_buffer(device: &wgpu::Device, size: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("pile mesh"),
        // wgpu: a zero-sized buffer can't be bound.
        size: size.max(4),
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::{DVec4, Vec3};

    /// A light in a pile's skin doesn't list it; one clear of it does, and
    /// one whose falloff doesn't reach the pile's bounds doesn't.
    #[test]
    fn a_light_lists_a_pile_only_from_outside_its_skin() {
        let pile = Pile::new(vec![DVec4::new(0.0, 0.0, 0.5, 0.5)], 0.25);
        let bounds = pile.bounds(pile.k * GROWTH).expect("the pile has a sphere");
        let light = |x: f64, reach: f64| PointLight {
            position: DVec3::new(x, 0.0, 0.5),
            box_min: DVec3::splat(-10.0),
            box_max: DVec3::splat(10.0),
            colour: Vec3::ONE,
            reach: Some(reach),
        };
        assert!(!lists_pile(bounds, &pile, &light(0.0, 5.0)), "a light inside the pile");
        // At the centre's height, the sheet's cone is 0.65 m out, and the
        // skin reaches 0.72 m.
        assert!(!lists_pile(bounds, &pile, &light(0.68, 5.0)), "a light in the skin");
        assert!(lists_pile(bounds, &pile, &light(0.8, 5.0)), "a light clear of it");
        assert!(!lists_pile(bounds, &pile, &light(8.0, 1.0)), "a light whose falloff stops short");
    }
}
