//! The gamepad tester, in its first form: it logs every change in player 0's
//! controller, tick by tick, and every change in the game's focus.
//!
//! Each line starts with the tick it was seen on. A digital control is
//! logged when it's pressed or released, or its `down` changes, with its
//! counts for that tick, so a tap between two ticks shows as one press and
//! one release on one line. An analog value is logged when it moves by at
//! least [`ANALOG_STEP`] from the last value logged, or comes to rest or to
//! full, so noise and slow drift don't flood the log. Nothing is drawn; it
//! runs windowed, so focus can be lost and regained without leaving
//! fullscreen.
//!
//! Tilt is a turn per tick, too small in any one tick for those steps, so
//! it's added up into a total turn instead. The total is logged every
//! [`TURN_STEP`] of distance travelled, in any direction, so small circles
//! and jiggles that end where they began are logged too, and where each turn
//! stops, with that turn's peak speed. Each press of the menu control
//! (Select, or Tab) requests the right analog's next mode: Tilt, then Stick,
//! then Cursor.

#![forbid(unsafe_code)]

use geeb::{
    Cart, CartCtx, PreparedCart,
    config::{CartConfig, WindowSettings},
    geeb_main,
    input::{Controller, Digital, Modular, ModularMode},
    time::Duration,
    wgpu,
};

/// The colour the framebuffer is cleared to each frame.
const BACKGROUND: wgpu::Color = wgpu::Color { r: 0.02, g: 0.02, b: 0.02, a: 1.0 };

/// How far an analog value moves before it's logged again.
const ANALOG_STEP: f32 = 0.05;

/// How close to rest or to full counts as there.
const AT_END: f32 = 1e-4;

/// How far Tilt travels, in any direction, before its total turn is logged
/// again: 5°.
const TURN_STEP: f32 = 5.0_f32.to_radians();

/// The tester's state: what it last saw and logged.
struct Tester {
    /// Ticks since the cart started, the first being 1.
    tick: u64,
    /// The game's focus at the previous tick, `None` before the first.
    focus: Option<bool>,
    /// Player 0's controller at the previous tick.
    previous: Controller,
    /// The analog values as last logged, in [`analogs`]'s order.
    logged: Vec<f32>,
    /// Tilt's total turn since the start, in radians: turned left (x) and
    /// looked up (y).
    turned: [f32; 2],
    /// How far Tilt has travelled since the start, in radians: each tick's
    /// turn added up as a length, whatever its direction.
    travelled: f32,
    /// [`travelled`](Self::travelled) as last logged.
    travelled_logged: f32,
    /// The fastest Tilt has turned since the last turn stopped, in radians a
    /// second.
    peak_speed: f32,
}

impl Cart for Tester {
    fn prepare() -> PreparedCart<Self> {
        PreparedCart {
            init: Box::new(|_| {
                log::info!("tester: logging player 0's controller and the game's focus");
                Ok(Self {
                    tick: 0,
                    focus: None,
                    previous: Controller::default(),
                    logged: Vec::new(),
                    turned: [0.0; 2],
                    travelled: 0.0,
                    travelled_logged: 0.0,
                    peak_speed: 0.0,
                })
            }),
            config: CartConfig {
                window: WindowSettings {
                    title: "GEEB: tester".to_owned(),
                    fullscreen: false,
                    ..WindowSettings::default()
                },
                ..CartConfig::default()
            },
            report: None,
        }
    }

    fn tick(&mut self, ctx: &mut CartCtx<'_>, dt: Duration) {
        self.tick += 1;
        let tick = self.tick;

        let focus = ctx.has_focus();
        if self.focus != Some(focus) {
            log::info!("{tick:>7} focus: {focus}");
            self.focus = Some(focus);
        }

        let Some(&controller) = ctx.controller_for(0) else {
            return;
        };

        for ((name, now), (_, before)) in digitals(&controller).into_iter().zip(digitals(&self.previous)) {
            if now.presses > 0 || now.releases > 0 || now.down != before.down {
                log::info!("{tick:>7} {name}: down {}, pressed {}, released {}", now.down, now.presses, now.releases);
            }
        }

        if std::mem::discriminant(&controller.r_analog) != std::mem::discriminant(&self.previous.r_analog) {
            log::info!("{tick:>7} right analog: now {}", mode_name(controller.r_analog));
        }
        if controller.menu.presses > 0 {
            let next = match controller.r_analog {
                Modular::Tilt(_) => ModularMode::Stick,
                Modular::Stick(_) => ModularMode::Cursor,
                Modular::Cursor(_) => ModularMode::Tilt,
            };
            ctx.request_right_stick_mode(next, 0);
        }

        self.log_turn(tick, &controller, dt);

        let analogs = analogs(&controller);
        self.logged.resize(analogs.len(), 0.0);
        for ((name, now), logged) in analogs.into_iter().zip(&mut self.logged) {
            let moved = (now - *logged).abs() >= ANALOG_STEP;
            let reached_an_end =
                (now.abs() < AT_END || (now.abs() - 1.0).abs() < AT_END) && (now - *logged).abs() >= AT_END;
            if moved || reached_an_end {
                // Rest is printed as 0, not as a tiny negative's -0.000.
                let shown = if now.abs() < AT_END { 0.0 } else { now };
                log::info!("{tick:>7} {name}: {shown:.3}");
                *logged = now;
            }
        }

        self.previous = controller;
    }

    fn draw(&mut self, ctx: &mut CartCtx<'_>) {
        let view = ctx.framebuffer();
        drop(ctx.encoder().begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(BACKGROUND), store: wgpu::StoreOp::Store },
            })],
            ..wgpu::RenderPassDescriptor::default()
        }));
    }
}

impl Tester {
    /// Adds this tick's Tilt, a tick of `dt`, to the total turn and the
    /// distance travelled. Logs both once it has travelled [`TURN_STEP`]
    /// since last logged, and when a turn stops, with the turn's peak speed.
    ///
    /// The totals don't depend on the tick rate, but the speed in any one
    /// tick does, as ticks follow frames.
    fn log_turn(&mut self, tick: u64, controller: &Controller, dt: Duration) {
        let now = controller.r_analog.tilt().unwrap_or_default();
        let before = self.previous.r_analog.tilt().unwrap_or_default();
        self.turned[0] += now.x;
        self.turned[1] += now.y;
        self.travelled += now.length();
        if !dt.is_zero() {
            self.peak_speed = self.peak_speed.max(now.length() / dt.as_secs_f32());
        }

        let [left, up] = self.turned.map(f32::to_degrees);
        let travelled = self.travelled.to_degrees();
        let stopped = now.abs().max_element() < AT_END && before.abs().max_element() >= AT_END;
        if stopped {
            let peak = self.peak_speed.to_degrees();
            log::info!(
                "{tick:>7} turned: left {left:.1}°, up {up:.1}°, travelled {travelled:.1}°, stopped (peak {peak:.0}°/s)"
            );
            self.travelled_logged = self.travelled;
            self.peak_speed = 0.0;
        } else if self.travelled - self.travelled_logged >= TURN_STEP {
            log::info!("{tick:>7} turned: left {left:.1}°, up {up:.1}°, travelled {travelled:.1}°");
            self.travelled_logged = self.travelled;
        }
    }
}

/// Every digital control on `controller`, named. The right stick's
/// directions read as up unless the right analog is in `Stick` mode.
fn digitals(controller: &Controller) -> [(&'static str, Digital); 24] {
    let right = controller.r_analog.stick().unwrap_or_default().state;
    let c = controller;
    [
        ("d-pad north", c.dir.north),
        ("d-pad east", c.dir.east),
        ("d-pad south", c.dir.south),
        ("d-pad west", c.dir.west),
        ("face north", c.face.north),
        ("face east", c.face.east),
        ("face south", c.face.south),
        ("face west", c.face.west),
        ("menu", c.menu),
        ("pause", c.pause),
        ("left click", c.l_click),
        ("right click", c.r_click),
        ("left shoulder", c.l_shoulder),
        ("right shoulder", c.r_shoulder),
        ("left trigger", c.l_trigger.state),
        ("right trigger", c.r_trigger.state),
        ("left stick north", c.l_analog.state.north),
        ("left stick east", c.l_analog.state.east),
        ("left stick south", c.l_analog.state.south),
        ("left stick west", c.l_analog.state.west),
        ("right stick north", right.north),
        ("right stick east", right.east),
        ("right stick south", right.south),
        ("right stick west", right.west),
    ]
}

/// Every analog value on `controller`, named, one axis each. The right
/// analog's values are those of its current mode, and zero in the others.
/// Tilt isn't here: [`Tester::log_turn`] logs it.
fn analogs(controller: &Controller) -> [(&'static str, f32); 8] {
    let c = controller;
    let cursor = c.r_analog.cursor().unwrap_or_default().pixels;
    let stick = c.r_analog.stick().unwrap_or_default().value;
    [
        ("left stick x", c.l_analog.value.x),
        ("left stick y", c.l_analog.value.y),
        ("left trigger", c.l_trigger.value),
        ("right trigger", c.r_trigger.value),
        ("cursor x", cursor.x),
        ("cursor y", cursor.y),
        ("right stick x", stick.x),
        ("right stick y", stick.y),
    ]
}

/// The right analog's mode, for the log.
const fn mode_name(reading: Modular) -> &'static str {
    match reading {
        Modular::Tilt(_) => "Tilt",
        Modular::Cursor(_) => "Cursor",
        Modular::Stick(_) => "Stick",
    }
}

geeb_main!(Tester, "moe", "notvery", "geeb-tester");
