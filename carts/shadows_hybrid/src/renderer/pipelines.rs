//! Every render pipeline of the frame, and the fixed-function state that
//! makes the algorithm work: the stencil operations that count volumes,
//! the depth biases that keep a surface from shadowing itself, and the
//! blending that adds lights up.
//!
//! *Fixed-function* state is what the GPU does around the shaders, set
//! when a pipeline is built rather than programmed:
//!
//! - **The depth test** compares each fragment's depth with the depth
//!   buffer's, by a comparison such as `Greater`, and drops it if the test
//!   fails; with depth writes on, a passing fragment's depth replaces the
//!   stored one.
//! - **The stencil test and operations:** each fragment can compare the
//!   stencil value against a *reference*, and then change it, by separate
//!   operations for when the stencil test fails, when the depth test fails,
//!   and when both pass, and separately again for front and back faces.
//!   That's what counts volumes in and out (`volumes`).
//! - **Depth bias** nudges a triangle's depth before the test, by a
//!   constant and by how steeply the triangle slants from the view. Two
//!   surfaces at the same depth, such as a volume's front cap lying on its
//!   caster's lit face, would otherwise win and lose the test pixel by
//!   pixel, in speckles called *acne*.
//! - **Blending** combines the shader's colour with what the target
//!   already holds: replaced, added, or mixed by alpha. Lights add.
//!
//! Some choices are made in the shaders but fixed per pipeline: WGSL's
//! `override` constants, set as the pipeline is built, which the compiler
//! treats as constants, dropping the branches a run doesn't take.
//!
//! Each pipeline's important options are documented where it's built.

use super::VOLUME_VERTEX_SIZE;
use super::piles::{ATLAS_FORMAT, MASK_FORMAT};
use super::targets::{ACCUMULATION_FORMAT, ALBEDO_FORMAT, DEPTH_FORMAT, NORMAL_FORMAT};
use crate::geometry::surface::Vertex;
use crate::settings::{self, PileView};
use crate::volumes::extrude::VERTEX_SIZE;
use crate::volumes::{Counting, Part};
use geeb::wgpu;

/// Modulates surface albedo by a low-contrast checkerboard in texture
/// space, to show UVs (and that the T-junction step leaves them intact).
/// Off, since the carpet shows them as well.
///
/// wgpu: passed to `scene.wgsl` as a pipeline-overridable constant
/// (`override CHECKERBOARD: bool`), set when each pipeline is created. The
/// shader compiler sees it as a constant and drops the unused branch, so
/// switching it costs nothing per pixel and needs no shader text edits.
const CHECKERBOARD: bool = false;

/// Pushes the side and back faces of shadow volumes away from the camera,
/// so where one meets a receiver at a depth tie, as a standing brush's side
/// faces meet the floor along its base, it consistently loses. The slope
/// term covers faces seen at grazing angles; too much detaches contact
/// shadows. Negative, because with reversed Z "farther" means smaller
/// depth.
///
/// The constant term is in units of the depth format's precision, so it
/// pushes further with fixed-point depth than with float. The clamp is in
/// depth units, so it is the same either way.
///
/// The clamp matters. Slope bias grows without limit as a face turns
/// edge-on, and there it is very sensitive to tiny differences between
/// nearly coplanar triangles. Two volumes meeting on a shared plane then get
/// visibly different offsets, and lit specks appear where their shadows
/// meet on a receiver, as on the plate the brick wall shadows. Clamping
/// caps steep faces at the same value.
const VOLUME_BIAS: wgpu::DepthBiasState = wgpu::DepthBiasState { constant: -4, slope_scale: -1.0, clamp: -1e-6 };

/// As `VOLUME_BIAS`, for front caps, but with no clamp.
///
/// A front cap lies on its caster's lit face, and is drawn as different
/// triangles wherever the face gained corners from the T-junction step.
/// Elsewhere it's exactly the surface's triangles, fanned from the same
/// centre through the same f32 corners. At a glancing angle the face's depth
/// changes by far more than the clamp across a pixel, so the two
/// triangulations' rounding differs by more than the clamp, and the cap won
/// scattered pixels of its own face: shadow acne.
///
/// Unclamped, the slope term always covers that rounding. It comes almost
/// all from snapping vertex x and y to the subpixel grid, at least 4 bits
/// in Vulkan, which moves a triangle's depth by at most a sixteenth of the
/// face's depth change per pixel, `m`; two triangulations differ by at most
/// `m`/8, and the slope term pushes by `m`.
///
/// Caps need no clamp because they never need to win a depth test: a ray
/// that reaches a cap point meets the caster's own surface there first,
/// so the most a cap can do is tie. Pushing caps back any distance changes
/// no correct count.
const CAP_BIAS: wgpu::DepthBiasState = wgpu::DepthBiasState { clamp: 0.0, ..VOLUME_BIAS };

/// Adds the source colour to the target, and keeps the target's alpha.
const ADDITIVE: wgpu::BlendState = wgpu::BlendState {
    color: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Add,
    },
    alpha: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::Zero,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Add,
    },
};

/// The pipelines that count one kind of volume, and draw it for the debug
/// view.
pub(super) struct Counters {
    /// Caps and the rest, with z-pass then z-fail. Both faces drawn (front
    /// faces add, back faces subtract, or the reverse for z-fail); depth
    /// tested but never written; no fragment stage; `CAP_BIAS` for caps and
    /// `VOLUME_BIAS` for the rest.
    count: [[wgpu::RenderPipeline; 2]; 2],
    /// Debug view: the volumes added into the frame, green for z-pass and
    /// red for z-fail. Both faces drawn, no depth-stencil attachment.
    debug: [wgpu::RenderPipeline; 2],
}

impl Counters {
    /// The pipeline counting `part` of the volumes by `counting`.
    pub(super) const fn get(&self, counting: Counting, part: Part) -> &wgpu::RenderPipeline {
        &self.count[counting as usize][part as usize]
    }

    /// The pipeline drawing the volumes counted by `counting` for the
    /// debug view.
    pub(super) const fn debug(&self, counting: Counting) -> &wgpu::RenderPipeline {
        &self.debug[counting as usize]
    }
}

/// Every pipeline of the frame.
pub(super) struct Pipelines {
    /// Depth test `Greater` with depth writes on, back faces culled: lays
    /// down the frame's depth. Writes ambient to the frame and the surface
    /// to the G-buffer.
    pub(super) gbuffer: wgpu::RenderPipeline,
    /// The G-buffer pass for the trash piles, and for the balls out of
    /// them: the material projected along all three axes.
    pub(super) gbuffer_pile: wgpu::RenderPipeline,
    pub(super) gbuffer_ball: wgpu::RenderPipeline,
    /// The still volumes: positions, from their slots.
    pub(super) still: Counters,
    /// The moving volumes: homogeneous positions, indexed, from the compute
    /// shader's draws.
    pub(super) moving: Counters,
    /// Shading one light from the G-buffer where the stencil count is 0,
    /// added into the lights' target, through the light's grown box: with
    /// the eye outside it, its front faces, depth `Greater`, so only surfaces
    /// behind them shade; with the eye inside or near it, its back faces,
    /// depth `LessEqual`, so only surfaces in front of them do. Indexed by
    /// whether the eye is near.
    pub(super) shade: [wgpu::RenderPipeline; 2],
    /// A fullscreen triangle adding the lights' accumulation into the frame.
    pub(super) composite: wgpu::RenderPipeline,
    /// A pile's field, baked into its slot of the atlas, a slice a draw.
    pub(super) bake_pile: wgpu::RenderPipeline,
    /// A light's half-resolution pile shadow mask.
    pub(super) pile_mask: wgpu::RenderPipeline,
    /// Debug view: a fullscreen triangle added into the frame where the
    /// stencil count is at least the reference. Depth test `Always`, so the
    /// background shows its count too.
    pub(super) count: wgpu::RenderPipeline,
    /// Debug overlay: surfaces again, depth test `Equal` against the
    /// G-buffer pass, so a line on a surface is exactly as deep as the
    /// surface. Alpha blended dark into the frame, which keeps its alpha.
    pub(super) edges: wgpu::RenderPipeline,
}

/// The bind group layouts the pipelines are built against.
pub(super) struct Layouts<'a> {
    pub(super) camera: &'a wgpu::BindGroupLayout,
    pub(super) light: &'a wgpu::BindGroupLayout,
    pub(super) gbuffer: &'a wgpu::BindGroupLayout,
    pub(super) material: &'a wgpu::BindGroupLayout,
    pub(super) accumulation: &'a wgpu::BindGroupLayout,
    pub(super) pile: &'a wgpu::BindGroupLayout,
}

/// What differs between the frame's pipelines.
pub(super) struct Spec<'a> {
    pub(super) label: &'a str,
    pub(super) module: &'a wgpu::ShaderModule,
    pub(super) layout: &'a wgpu::PipelineLayout,
    pub(super) vertex: &'a str,
    /// `None` for a pipeline that makes its own vertices.
    pub(super) vertex_layout: Option<wgpu::VertexBufferLayout<'a>>,
    /// The fragment entry point, or `None` for a pass with no colour target.
    pub(super) fragment: Option<&'a str>,
    /// Values for the shader's `override` constants, by name.
    pub(super) overrides: &'a [(&'a str, f64)],
    pub(super) targets: Vec<wgpu::ColorTargetState>,
    pub(super) cull: Option<wgpu::Face>,
    /// `None` for a pipeline used in a pass without depth and stencil.
    pub(super) depth_stencil: Option<wgpu::DepthStencilState>,
}

/// The pipeline `spec` describes.
pub(super) fn build(device: &wgpu::Device, spec: Spec<'_>) -> wgpu::RenderPipeline {
    build_with(device, spec, &[])
}

/// As [`build`], with `more` vertex buffers after the spec's.
fn build_with(device: &wgpu::Device, spec: Spec<'_>, more: &[wgpu::VertexBufferLayout<'_>]) -> wgpu::RenderPipeline {
    let buffers: Vec<_> = spec.vertex_layout.into_iter().chain(more.iter().cloned()).map(Some).collect();
    let targets: Vec<_> = spec.targets.into_iter().map(Some).collect();
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(spec.label),
        layout: Some(spec.layout),
        vertex: wgpu::VertexState {
            module: spec.module,
            entry_point: Some(spec.vertex),
            buffers: &buffers,
            compilation_options: wgpu::PipelineCompilationOptions { constants: spec.overrides, ..Default::default() },
        },
        primitive: wgpu::PrimitiveState { cull_mode: spec.cull, ..Default::default() },
        depth_stencil: spec.depth_stencil,
        multisample: wgpu::MultisampleState::default(),
        fragment: spec.fragment.map(|entry_point| wgpu::FragmentState {
            module: spec.module,
            entry_point: Some(entry_point),
            targets: &targets,
            compilation_options: wgpu::PipelineCompilationOptions { constants: spec.overrides, ..Default::default() },
        }),
        multiview_mask: None,
        cache: None,
    })
}

/// Depth and stencil state for a pipeline.
pub(super) const fn depth_stencil(
    depth_write: bool,
    depth_compare: wgpu::CompareFunction,
    stencil: wgpu::StencilState,
    bias: wgpu::DepthBiasState,
) -> wgpu::DepthStencilState {
    wgpu::DepthStencilState {
        format: DEPTH_FORMAT,
        depth_write_enabled: Some(depth_write),
        depth_compare: Some(depth_compare),
        stencil,
        bias,
    }
}

/// A colour target of `format`, blended by `blend`, writing `write_mask`.
const fn colour(
    format: wgpu::TextureFormat,
    blend: Option<wgpu::BlendState>,
    write_mask: wgpu::ColorWrites,
) -> wgpu::ColorTargetState {
    wgpu::ColorTargetState { format, blend, write_mask }
}

impl Pipelines {
    /// Every pipeline, against `layouts`, writing a frame of `frame`'s
    /// format.
    pub(super) fn new(device: &wgpu::Device, layouts: &Layouts<'_>, frame: wgpu::TextureFormat) -> Self {
        let scene = device.create_shader_module(wgpu::include_wgsl!("scene.wgsl"));
        let deferred = device.create_shader_module(wgpu::include_wgsl!("deferred.wgsl"));
        let layout = |label, groups: &[Option<&wgpu::BindGroupLayout>]| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: groups,
                immediate_size: 0,
            })
        };
        let scene_layout = layout("scene layout", &[Some(layouts.camera)]);
        // Only the G-buffer pass samples the material.
        let surface_pipeline_layout = layout("g-buffer layout", &[Some(layouts.camera), Some(layouts.material)]);
        let lighting_layout = layout(
            "lighting layout",
            &[Some(layouts.camera), Some(layouts.light), Some(layouts.gbuffer), Some(layouts.pile)],
        );
        // The bake reads only the piles' spheres and headers, through a
        // light group.
        let bake_layout = layout("pile bake layout", &[None, Some(layouts.light)]);
        // wgpu: groups the shader doesn't use are left out, as `None`.
        let composite_layout = layout("composite layout", &[None, None, None, Some(layouts.accumulation)]);

        let surface_layout = wgpu::VertexBufferLayout {
            array_stride: (Vertex::FLOATS * size_of::<f32>()) as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            // 4 is a ball's own place, from the instance buffer.
            attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 3 => Float32x2, 5 => Float32],
        };
        let still_layout = wgpu::VertexBufferLayout {
            array_stride: VOLUME_VERTEX_SIZE,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &wgpu::vertex_attr_array![0 => Float32x3],
        };
        // Homogeneous: `w` is 0 for the far vertices at infinity.
        let moving_layout = wgpu::VertexBufferLayout {
            array_stride: VERTEX_SIZE,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &wgpu::vertex_attr_array![0 => Float32x4],
        };

        let checkerboard = ("CHECKERBOARD", f64::from(u8::from(CHECKERBOARD)));
        let scene_overrides = [checkerboard];
        let z_fail_overrides = [checkerboard, ("DEBUG_Z_FAIL", 1.0)];
        let all = wgpu::ColorWrites::ALL;

        let counters = |vertex: &str, vertex_layout: &wgpu::VertexBufferLayout<'_>| {
            let count = |label, stencil, bias| {
                build(
                    device,
                    Spec {
                        label,
                        module: &scene,
                        layout: &scene_layout,
                        vertex,
                        vertex_layout: Some(vertex_layout.clone()),
                        fragment: None,
                        overrides: &scene_overrides,
                        targets: Vec::new(),
                        cull: None,
                        depth_stencil: Some(depth_stencil(false, wgpu::CompareFunction::Greater, stencil, bias)),
                    },
                )
            };
            // The debug view of the volumes draws into the frame, in a pass
            // of its own with no depth-stencil attachment.
            let debug = |label, overrides| {
                build(
                    device,
                    Spec {
                        label,
                        module: &scene,
                        layout: &scene_layout,
                        vertex,
                        vertex_layout: Some(vertex_layout.clone()),
                        fragment: Some("fs_debug_volume"),
                        overrides,
                        targets: vec![colour(frame, Some(ADDITIVE), all)],
                        cull: None,
                        depth_stencil: None,
                    },
                )
            };
            Counters {
                count: [
                    [
                        count("caps, z-pass", z_pass_stencil(), CAP_BIAS),
                        count("volumes, z-pass", z_pass_stencil(), VOLUME_BIAS),
                    ],
                    [
                        count("caps, z-fail", z_fail_stencil(), CAP_BIAS),
                        count("volumes, z-fail", z_fail_stencil(), VOLUME_BIAS),
                    ],
                ],
                debug: [
                    debug("debug volumes, z-pass", &scene_overrides),
                    debug("debug volumes, z-fail", &z_fail_overrides),
                ],
            }
        };

        // The trash piles' test reads two settings as override constants,
        // so the compiler drops the paths a run doesn't take.
        let settings = settings::get();
        let pile_view = match settings.pile_view {
            PileView::Off => 0.0,
            PileView::Steps => 1.0,
            PileView::Classes => 2.0,
            PileView::Capped => 3.0,
        };
        let pile_overrides = [("PILE_VIEW", pile_view), ("PILE_HALF", f64::from(u8::from(settings.pile_half)))];

        // Shading through the light's box: its near side from outside, its
        // far side from inside or near it.
        let box_side = |cull, compare| {
            build(
                device,
                Spec {
                    label: "shade light",
                    module: &deferred,
                    layout: &lighting_layout,
                    vertex: "vs_box",
                    vertex_layout: Some(still_layout.clone()),
                    fragment: Some("fs_shade"),
                    overrides: &pile_overrides,
                    targets: vec![colour(ACCUMULATION_FORMAT, Some(ADDITIVE), all)],
                    cull: Some(cull),
                    depth_stencil: Some(depth_stencil(
                        false,
                        compare,
                        stencil_equal_zero(),
                        wgpu::DepthBiasState::default(),
                    )),
                },
            )
        };

        // The surfaces' G-buffer targets, replaced, not blended: the
        // G-buffer pass writes every target first.
        let gbuffer_targets = || {
            vec![
                colour(frame, None, all),
                colour(ALBEDO_FORMAT, None, all),
                colour(NORMAL_FORMAT, None, all),
                colour(NORMAL_FORMAT, None, all),
            ]
        };
        let gbuffer_depth = Some(depth_stencil(
            true,
            wgpu::CompareFunction::Greater,
            wgpu::StencilState::default(),
            wgpu::DepthBiasState::default(),
        ));
        // The piles' and the balls' G-buffer pipelines differ from the
        // brushes' only in their shaders, and the balls' instances.
        let triplanar = |label, vertex| Spec {
            label,
            module: &scene,
            layout: &surface_pipeline_layout,
            vertex,
            vertex_layout: Some(surface_layout.clone()),
            fragment: Some("fs_gbuffer_triplanar"),
            overrides: &scene_overrides,
            targets: gbuffer_targets(),
            cull: Some(wgpu::Face::Back),
            depth_stencil: gbuffer_depth.clone(),
        };
        // Per ball: its centre, then its radius.
        let ball_instance = wgpu::VertexBufferLayout {
            array_stride: 16,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &wgpu::vertex_attr_array![4 => Float32x4],
        };

        Self {
            gbuffer: build(
                device,
                Spec {
                    label: "g-buffer",
                    module: &scene,
                    layout: &surface_pipeline_layout,
                    vertex: "vs_surface",
                    vertex_layout: Some(surface_layout.clone()),
                    fragment: Some("fs_gbuffer"),
                    overrides: &scene_overrides,
                    targets: gbuffer_targets(),
                    cull: Some(wgpu::Face::Back),
                    depth_stencil: gbuffer_depth.clone(),
                },
            ),
            gbuffer_pile: build(device, triplanar("g-buffer, piles", "vs_pile")),
            gbuffer_ball: build_with(device, triplanar("g-buffer, balls", "vs_ball"), &[ball_instance]),
            still: counters("vs_volume", &still_layout),
            moving: counters("vs_moving_volume", &moving_layout),
            shade: [
                box_side(wgpu::Face::Back, wgpu::CompareFunction::Greater),
                box_side(wgpu::Face::Front, wgpu::CompareFunction::LessEqual),
            ],
            composite: build(
                device,
                Spec {
                    label: "add accumulation",
                    module: &deferred,
                    layout: &composite_layout,
                    vertex: "vs_fullscreen",
                    vertex_layout: None,
                    fragment: Some("fs_composite"),
                    overrides: &[],
                    targets: vec![colour(frame, Some(ADDITIVE), all)],
                    cull: None,
                    depth_stencil: None,
                },
            ),
            bake_pile: build(
                device,
                Spec {
                    label: "bake pile field",
                    module: &deferred,
                    layout: &bake_layout,
                    vertex: "vs_bake",
                    vertex_layout: None,
                    fragment: Some("fs_bake"),
                    overrides: &pile_overrides,
                    targets: vec![colour(ATLAS_FORMAT, None, all)],
                    cull: None,
                    depth_stencil: None,
                },
            ),
            pile_mask: build(
                device,
                Spec {
                    label: "pile shadow mask",
                    module: &deferred,
                    layout: &lighting_layout,
                    vertex: "vs_fullscreen",
                    vertex_layout: None,
                    fragment: Some("fs_pile_mask"),
                    overrides: &pile_overrides,
                    targets: vec![colour(MASK_FORMAT, None, all)],
                    cull: None,
                    depth_stencil: None,
                },
            ),
            count: build(
                device,
                Spec {
                    label: "count",
                    module: &scene,
                    layout: &scene_layout,
                    vertex: "vs_fullscreen",
                    vertex_layout: None,
                    fragment: Some("fs_count"),
                    overrides: &scene_overrides,
                    targets: vec![colour(frame, Some(ADDITIVE), all)],
                    cull: None,
                    depth_stencil: Some(depth_stencil(
                        false,
                        wgpu::CompareFunction::Always,
                        stencil_at_least_reference(),
                        wgpu::DepthBiasState::default(),
                    )),
                },
            ),
            edges: build(
                device,
                Spec {
                    label: "edges",
                    module: &scene,
                    layout: &scene_layout,
                    vertex: "vs_surface",
                    vertex_layout: Some(surface_layout),
                    fragment: Some("fs_edges"),
                    overrides: &scene_overrides,
                    targets: vec![colour(
                        frame,
                        Some(wgpu::BlendState {
                            color: wgpu::BlendState::ALPHA_BLENDING.color,
                            alpha: wgpu::BlendComponent {
                                src_factor: wgpu::BlendFactor::Zero,
                                dst_factor: wgpu::BlendFactor::One,
                                operation: wgpu::BlendOperation::Add,
                            },
                        }),
                        all,
                    )],
                    cull: Some(wgpu::Face::Back),
                    depth_stencil: Some(depth_stencil(
                        false,
                        wgpu::CompareFunction::Equal,
                        wgpu::StencilState::default(),
                        wgpu::DepthBiasState::default(),
                    )),
                },
            ),
        }
    }
}

/// The volume pipelines' stencil `fail_op`. Their stencil test is `Always`,
/// so it never fails and this never runs.
///
/// wgpu: on Vulkan every pipeline declares the stencil reference as dynamic
/// state, but wgpu only sets it for pipelines whose stencil state reads it,
/// so the validation layer reports every volume draw as using an unset
/// reference. `Replace` reads it, so wgpu sets it and the report goes.
const NEVER_RUNS: wgpu::StencilOperation = wgpu::StencilOperation::Replace;

/// Z-pass ([`Counting::ZPass`]): count volume faces that pass the depth
/// test, front faces adding one and back faces taking one away.
///
/// Wrapping, not clamping, ops: with overlapping volumes a back face can
/// arrive before its front face and take the count below zero for a while.
fn z_pass_stencil() -> wgpu::StencilState {
    let face = |pass_op| wgpu::StencilFaceState {
        compare: wgpu::CompareFunction::Always,
        fail_op: NEVER_RUNS,
        depth_fail_op: wgpu::StencilOperation::Keep,
        pass_op,
    };
    wgpu::StencilState {
        front: face(wgpu::StencilOperation::IncrementWrap),
        back: face(wgpu::StencilOperation::DecrementWrap),
        read_mask: 0xff,
        write_mask: 0xff,
    }
}

/// Z-fail ([`Counting::ZFail`]): count volume faces that fail the depth
/// test, back faces adding one and front faces taking one away.
fn z_fail_stencil() -> wgpu::StencilState {
    let face = |depth_fail_op| wgpu::StencilFaceState {
        compare: wgpu::CompareFunction::Always,
        fail_op: NEVER_RUNS,
        depth_fail_op,
        pass_op: wgpu::StencilOperation::Keep,
    };
    wgpu::StencilState {
        front: face(wgpu::StencilOperation::DecrementWrap),
        back: face(wgpu::StencilOperation::IncrementWrap),
        read_mask: 0xff,
        write_mask: 0xff,
    }
}

/// Pass only where the count equals the reference, 0: outside every
/// volume. Read-only. Shading through a box lights each pixel once, so
/// unlike a forward light pass drawing surfaces, two coplanar faces can't
/// both add the light.
const fn stencil_equal_zero() -> wgpu::StencilState {
    let face = wgpu::StencilFaceState {
        compare: wgpu::CompareFunction::Equal,
        fail_op: wgpu::StencilOperation::Keep,
        depth_fail_op: wgpu::StencilOperation::Keep,
        pass_op: wgpu::StencilOperation::Keep,
    };
    wgpu::StencilState { front: face, back: face, read_mask: 0xff, write_mask: 0x00 }
}

/// Pass only where the count is at least the reference. Read-only.
///
/// wgpu: the comparison puts the reference first, so `LessEqual` passes
/// where reference <= count.
const fn stencil_at_least_reference() -> wgpu::StencilState {
    let face = wgpu::StencilFaceState {
        compare: wgpu::CompareFunction::LessEqual,
        fail_op: wgpu::StencilOperation::Keep,
        depth_fail_op: wgpu::StencilOperation::Keep,
        pass_op: wgpu::StencilOperation::Keep,
    };
    wgpu::StencilState { front: face, back: face, read_mask: 0xff, write_mask: 0x00 }
}

/// The occlusion queries' pipeline: each light's box against the G-buffer
/// pass's depth, with no fragment stage and no colour target, as only
/// whether any sample passes the depth test matters. Both faces drawn, so
/// the winding can't drop one; a far face passing only makes a light count
/// as seen.
pub(super) fn occlusion(device: &wgpu::Device, camera: &wgpu::BindGroupLayout) -> wgpu::RenderPipeline {
    let module = device.create_shader_module(wgpu::include_wgsl!("scene.wgsl"));
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("occlusion layout"),
        bind_group_layouts: &[Some(camera)],
        immediate_size: 0,
    });
    build(
        device,
        Spec {
            label: "occlusion boxes",
            module: &module,
            layout: &layout,
            vertex: "vs_volume",
            vertex_layout: Some(wgpu::VertexBufferLayout {
                array_stride: VOLUME_VERTEX_SIZE,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![0 => Float32x3],
            }),
            fragment: None,
            overrides: &[],
            targets: Vec::new(),
            cull: None,
            depth_stencil: Some(depth_stencil(
                false,
                wgpu::CompareFunction::Greater,
                wgpu::StencilState::default(),
                wgpu::DepthBiasState::default(),
            )),
        },
    )
}
