//! Runs the compute shader on the scene and reads back what it built.
//!
//! These need a GPU. Where no adapter can be opened, as on a machine with
//! no Vulkan driver, each test says so on stderr and passes without
//! checking anything.

use super::*;
use crate::camera::FlyCamera;
use crate::scenes;
use std::collections::HashMap;

/// The test's device and queue, or `None` without a usable adapter.
fn gpu() -> Option<(wgpu::Device, wgpu::Queue)> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
        eprintln!("no GPU adapter; skipping");
        return None;
    };
    // The limits and features GEEB asks for, so the shader is checked
    // against what the cart gets.
    let descriptor = wgpu::DeviceDescriptor {
        required_limits: wgpu::Limits::defaults(),
        required_features: wgpu::Features::TIMESTAMP_QUERY | wgpu::Features::RG11B10UFLOAT_RENDERABLE,
        ..Default::default()
    };
    let gpu = pollster::block_on(adapter.request_device(&descriptor)).ok();
    match &gpu {
        Some(_) => eprintln!("on {}", adapter.get_info().name),
        None => eprintln!("no GPU device; skipping"),
    }
    gpu
}

/// Copies `buffer` back from the GPU.
fn read(device: &wgpu::Device, queue: &wgpu::Queue, buffer: &wgpu::Buffer) -> Vec<u8> {
    let staging = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("readback"),
        size: buffer.size(),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    encoder.copy_buffer_to_buffer(buffer, 0, &staging, 0, buffer.size());
    queue.submit([encoder.finish()]);
    staging.slice(..).map_async(wgpu::MapMode::Read, |result| result.expect("readback failed"));
    device.poll(wgpu::PollType::wait_indefinitely()).expect("poll failed");
    staging.slice(..).get_mapped_range().expect("buffer isn't mapped").to_vec()
}

fn words(bytes: &[u8]) -> Vec<u32> {
    bytes.as_chunks::<4>().0.iter().map(|&b| u32::from_ne_bytes(b)).collect()
}

/// What one dispatch built.
struct Built {
    vertices: Vec<Vec4>,
    indices: Vec<u32>,
    /// Each draw's index count and first index.
    draws: Vec<(u32, u32)>,
}

impl Built {
    /// The triangles of `light`'s draw for one counting and one part.
    fn triangles(&self, light: usize, counting: Counting, part: Part) -> Vec<[u32; 3]> {
        let (count, first) = self.draws[draw_index(light, counting, part)];
        let range = first as usize..(first + count) as usize;
        self.indices[range].as_chunks::<3>().0.to_vec()
    }

    /// Every triangle of `light`'s volumes, with whether it's a cap.
    fn all_triangles(&self, light: usize) -> Vec<([u32; 3], Part)> {
        let mut all = Vec::new();
        for counting in [Counting::ZPass, Counting::ZFail] {
            for part in Part::ALL {
                all.extend(self.triangles(light, counting, part).into_iter().map(|t| (t, part)));
            }
        }
        all
    }
}

/// Builds the volumes for `lights`, seen from `camera`, and reads them back.
fn build(gpu: &(wgpu::Device, wgpu::Queue), volumes: &Volumes, lights: &[PointLight], camera: &FlyCamera) -> Built {
    let (device, queue) = gpu;
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    volumes.build(queue, &mut encoder, lights, camera.eye, camera.near_corners(16.0 / 9.0));
    queue.submit([encoder.finish()]);
    let vertices = words(&read(device, queue, &volumes.vertices))
        .as_chunks::<4>()
        .0
        .iter()
        .map(|v| Vec4::from_array(v.map(f32::from_bits)))
        .collect();
    let indices = words(&read(device, queue, &volumes.indices));
    let draws = words(&read(device, queue, &volumes.draws)).as_chunks::<5>().0.iter().map(|d| (d[0], d[2])).collect();
    Built { vertices, indices, draws }
}

/// The scene's static lights, the lightning, and the moving light at
/// enough points of its path to fill the frame uniform.
fn lights() -> Vec<PointLight> {
    let mut lights = scenes::room::lights();
    lights.push(scenes::room::lightning());
    let moving = MAX_LIGHTS - lights.len();
    lights.extend((0..moving).map(|i| scenes::room::moving_light(i as f64 * std::f64::consts::TAU / moving as f64)));
    lights
}

/// Every brush, the movers' included, at rest.
fn brushes() -> Vec<ConvexHull> {
    let mut brushes = scenes::room::brushes();
    let movers = scenes::room::movers(brushes.len());
    brushes.extend(movers.iter().map(crate::scenes::movers::Mover::hull));
    brushes
}

fn viewpoint(name: &str) -> FlyCamera {
    scenes::room::viewpoints().into_iter().find(|(n, _)| *n == name).expect("no such viewpoint").1
}

/// Whether `face` of `brush` is lit from `light`, as the shader decides it
/// in f32, or `None` when the light is too near the margin to say.
fn lit(brush: &ConvexHull, face: usize, light: &PointLight) -> Option<bool> {
    let plane = brush.welded_plane(face);
    let distance = plane.normal.as_vec3().dot(light.position.as_vec3()) - plane.dist as f32;
    let margin = 1e-5;
    if (distance - margin).abs() < 1e-4 { None } else { Some(distance > margin) }
}

/// Every light's volumes are closed, whatever the camera and wherever
/// the movers are: every directed edge of every triangle is matched by
/// the same edge walked the other way. Front caps are exactly the lit
/// faces, made of the brushes' own vertices, facing the light. The whole
/// light's box lies on the light's side of every back-cap triangle, and no
/// stitch between back caps reaches into it, so the volumes cover all of
/// it.
#[test]
fn every_volume_is_closed_and_capped_by_its_lit_faces() {
    let Some(gpu) = gpu() else { return };
    let mut brushes = brushes();
    let lights = lights();
    let volumes = Volumes::new(&gpu.0, &brushes, &vec![true; brushes.len()], &vec![true; lights.len()]);
    let static_vertices = volumes.layout[0];
    let [first_far, per_light] = volumes.layout;
    // Each corner's face, as `(brush, face)`, in the order of `corners`.
    let corner_faces: Vec<(usize, usize)> = brushes
        .iter()
        .enumerate()
        .flat_map(|(b, brush)| {
            brush.faces.iter().enumerate().flat_map(move |(f, face)| face.winding.iter().map(move |_| (b, f)))
        })
        .collect();

    for state in ["at rest", "moved"] {
        if state == "moved" {
            // The lift at the top of its travel, flush with the canopy, and
            // the door half open.
            let movers = scenes::room::movers(scenes::room::brushes().len());
            for (mover, offset) in movers.iter().zip([DVec3::new(0.0, 1.0, 0.0), DVec3::new(0.0, 0.0, 4.5)]) {
                let hull = brushes[mover.brush].translated(offset);
                volumes.write_brush(&gpu.1, mover.brush, &hull);
                brushes[mover.brush] = hull;
            }
        }
        for camera in ["overview", "in shadow", "door"] {
            let built = build(&gpu, &volumes, &lights, &viewpoint(camera));
            for (index, light) in lights.iter().enumerate() {
                let context = format!("light {index}, movers {state}, from the {camera} viewpoint");
                let triangles = built.all_triangles(index);

                let mut balance: HashMap<(u32, u32), i32> = HashMap::new();
                for (t, _) in &triangles {
                    for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                        if a < b {
                            *balance.entry((a, b)).or_default() += 1;
                        } else {
                            *balance.entry((b, a)).or_default() -= 1;
                        }
                    }
                }
                assert!(balance.values().all(|&n| n == 0), "a volume is open: {context}");

                let position = light.position.as_vec3();
                for (t, part) in &triangles {
                    let [a, b, c] = t.map(|i| built.vertices[i as usize]);
                    if *part == Part::Caps {
                        assert!(t.iter().all(|&i| i < static_vertices), "a cap left its caster: {context}");
                        let normal = (b - a).truncate().cross((c - a).truncate()).normalize_or_zero();
                        let towards = (position - a.truncate()).normalize();
                        assert!(normal.dot(towards) >= -1e-4, "a cap faces away: {context}");
                    } else if t.iter().all(|&i| i >= static_vertices) && [a, b, c].iter().all(|v| v.w > 0.5) {
                        let corners = [a, b, c].map(|v| v.truncate().as_dvec3());
                        let faces = t.map(|i| corner_faces[((i - first_far) % per_light) as usize]);
                        // f32 rounding, at the scene's scale.
                        let slack = 1e-4;
                        if faces[0] == faces[1] && faces[1] == faces[2] {
                            // A back cap: each corner on or past the box's
                            // extent along its face's normal, up to the
                            // corner's own f32 rounding, which grows as far
                            // corners lie further out.
                            let (brush, face) = faces[0];
                            let normal = brushes[brush].welded_plane(face).normal;
                            let reach =
                                |n: DVec3| n.dot(DVec3::select(n.cmpgt(DVec3::ZERO), light.box_max, light.box_min));
                            for corner in corners {
                                let rounding = 4e-7 * corner.abs().max_element().max(1.0);
                                let short = reach(normal) - normal.dot(corner);
                                assert!(
                                    short <= rounding + 1e-6,
                                    "a back cap stops {short} inside the light's box: {context}"
                                );
                            }
                        } else {
                            let inside =
                                |p: DVec3| p.cmpgt(light.box_min + slack).all() && p.cmplt(light.box_max - slack).all();
                            assert!(
                                !corners.iter().any(|&p| inside(p)),
                                "a stitch reaches into the light's box: {context}"
                            );
                        }
                    }
                }

                // As many cap triangles as lit corners, from every brush
                // in the light's box with a lit face.
                let (mut fewest, mut most) = (0, 0);
                for brush in &brushes {
                    let (min, max) = brush.bounds();
                    let (min, max) = (min.as_vec3(), max.as_vec3());
                    if min.cmpgt(light.box_max.as_vec3()).any() || max.cmplt(light.box_min.as_vec3()).any() {
                        continue;
                    }
                    let faces: Vec<(usize, Option<bool>)> =
                        brush.faces.iter().enumerate().map(|(i, f)| (f.winding.len(), lit(brush, i, light))).collect();
                    if faces.iter().any(|(_, l)| *l != Some(false)) {
                        fewest += faces.iter().filter(|(_, l)| *l == Some(true)).map(|(n, _)| n).sum::<usize>();
                        most += faces.iter().filter(|(_, l)| *l != Some(false)).map(|(n, _)| n).sum::<usize>();
                    }
                }
                let caps = triangles.iter().filter(|(_, part)| *part == Part::Caps).count();
                assert!((fewest..=most).contains(&caps), "{caps} cap triangles, not {fewest} to {most}: {context}");
            }
        }
    }
}

/// Every far corner the shader wrote lies away from its light, along the
/// ray from the light through its own vertex, turned outward by no more
/// than the miter allows: a point on that ray, or the ray's direction at
/// infinity.
#[test]
fn far_vertices_point_away_from_the_light() {
    let Some(gpu) = gpu() else { return };
    let brushes = brushes();
    let lights = lights();
    let volumes = Volumes::new(&gpu.0, &brushes, &vec![true; brushes.len()], &vec![true; lights.len()]);
    let built = build(&gpu, &volumes, &lights, &viewpoint("overview"));
    let [first_far, per_light] = volumes.layout;
    let most_turn = MITER_LIMIT * SIDE_TILT * 1.01;

    // Each corner's vertex, in the order of the `corners` buffer.
    let corner_vertices: Vec<DVec3> = brushes
        .iter()
        .flat_map(|brush| brush.faces.iter().flat_map(|face| face.winding.iter().map(|&v| brush.vertices[v as usize])))
        .collect();

    for (index, light) in lights.iter().enumerate() {
        let used: std::collections::HashSet<u32> =
            built.all_triangles(index).iter().flat_map(|(t, _)| *t).filter(|&i| i >= first_far).collect();
        for far in used {
            let corner = far - first_far - index as u32 * per_light;
            assert!(corner < per_light, "light {index} uses another light's far vertex");
            let vertex = corner_vertices[corner as usize];
            let written = built.vertices[far as usize];
            let away = (vertex - light.position).normalize();
            let out =
                if written.w == 0.0 { written.truncate().as_dvec3() } else { written.truncate().as_dvec3() - vertex };
            // A face already past the reach keeps its corners in place.
            if written.w > 0.5 && out.length() < 1e-4 {
                continue;
            }
            // f32 rounding of the corner's position, over its distance out.
            let rounding = 1e-5 * vertex.length().max(1.0) / out.length();
            let turn = out.normalize().angle_between(away);
            assert!(turn <= most_turn + rounding, "light {index}'s far corner is turned {turn} radians");
        }
    }
}

/// Standing in the tall box's shadow from the warm light, the volume
/// around the eye is counted with z-fail, and volumes far from the eye
/// with z-pass.
#[test]
fn the_volume_around_the_eye_uses_z_fail() {
    let Some(gpu) = gpu() else { return };
    let brushes = brushes();
    let lights = lights();
    let volumes = Volumes::new(&gpu.0, &brushes, &vec![true; brushes.len()], &vec![true; lights.len()]);
    let built = build(&gpu, &volumes, &lights, &viewpoint("in shadow"));
    let warm = 0;
    assert_ne!(built.triangles(warm, Counting::ZFail, Part::Caps).len(), 0);
    assert_ne!(built.triangles(warm, Counting::ZPass, Part::Caps).len(), 0);
}

/// Only what moves is built. For a still light, every triangle is a mover's:
/// its own vertices or its far corners. The moving light's volumes are
/// exactly those a build treating everything as moving gives it.
#[test]
fn only_what_moves_is_built() {
    let Some(gpu) = gpu() else { return };
    let brushes = brushes();
    let statics = scenes::room::brushes().len();
    let brush_moves: Vec<bool> = (0..brushes.len()).map(|brush| brush >= statics).collect();
    let lights = lights();
    let moving = lights.len() - 1;
    let light_moves: Vec<bool> = (0..lights.len()).map(|light| light == moving).collect();
    let camera = viewpoint("overview");

    let volumes = Volumes::new(&gpu.0, &brushes, &brush_moves, &light_moves);
    let built = build(&gpu, &volumes, &lights, &camera);
    let everything = Volumes::new(&gpu.0, &brushes, &vec![true; brushes.len()], &vec![true; lights.len()]);
    let reference = build(&gpu, &everything, &lights, &camera);

    let [first_far, per_light] = volumes.layout;
    let movers = &volumes.placements[statics];
    let mover_near = movers.near..first_far;
    let mut mover_triangles = 0;
    for light in 0..moving {
        let mover_far =
            first_far + light as u32 * per_light + movers.corner..first_far + (light as u32 + 1) * per_light;
        for (triangle, _) in built.all_triangles(light) {
            assert!(
                triangle.iter().all(|i| mover_near.contains(i) || mover_far.contains(i)),
                "light {light} drew a triangle of a still brush: {triangle:?}"
            );
            mover_triangles += 1;
        }
    }
    assert!(mover_triangles > 0, "no mover cast for any still light");
    assert_eq!(built.all_triangles(moving).len(), reference.all_triangles(moving).len());
}

/// A still light has room only for the movers' volumes, the moving light
/// for every brush's. In the mall, which has no movers, the still lights
/// take no room at all, and the indices are the moving light's alone.
#[test]
fn only_what_moves_takes_room() {
    let Some(gpu) = gpu() else { return };
    for scene in [scenes::Scene::Room, scenes::Scene::Mall] {
        let mut brushes = scene.brushes();
        let statics = brushes.len();
        brushes.extend(scene.movers(statics).iter().map(crate::scenes::movers::Mover::hull));
        let brush_moves: Vec<bool> = (0..brushes.len()).map(|brush| brush >= statics).collect();
        let lights = scene.lights().len() + 2;
        let light_moves: Vec<bool> = (0..lights).map(|light| light == lights - 1).collect();
        let volumes = Volumes::new(&gpu.0, &brushes, &brush_moves, &light_moves);

        let most = |brushes: &[ConvexHull]| {
            brushes.iter().map(max_indices).fold([0, 0], |[caps, sides], (c, s)| [caps + c, sides + s])
        };
        let (every, movers) = (most(&brushes), most(&brushes[statics..]));
        for (light, &capacity) in volumes.capacities.iter().enumerate() {
            let expected = if light_moves[light] { every } else { movers };
            assert_eq!(capacity, expected, "light {light} in the {scene:?}");
        }
        let indices = u64::from(2 * (every[0] + every[1]) + 2 * (lights as u32 - 1) * (movers[0] + movers[1]));
        assert_eq!(volumes.indices.size(), (indices * 4).max(16), "the {scene:?}'s index buffer");
        if scene == scenes::Scene::Mall {
            assert_eq!(movers, [0, 0], "the mall has movers now");
        }
    }
}
