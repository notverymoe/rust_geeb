//! A blank cart: it opens a window, clears it each frame, and does nothing
//! else.
//!
//! It's a harness for whatever GEEB logs on its own. It runs windowed, so
//! focus can be lost and regained without leaving fullscreen.

#![forbid(unsafe_code)]

use geeb::{
    Cart, CartCtx, PreparedCart,
    config::{CartConfig, WindowSettings},
    geeb_main,
    time::Duration,
    wgpu,
};

/// The colour the framebuffer is cleared to each frame.
const BACKGROUND: wgpu::Color = wgpu::Color { r: 0.02, g: 0.02, b: 0.02, a: 1.0 };

/// The cart, which holds no state.
struct IdleCart;

impl Cart for IdleCart {
    fn prepare() -> PreparedCart<Self> {
        PreparedCart {
            init: Box::new(|_| Ok(Self)),
            config: CartConfig {
                window: WindowSettings {
                    title: "GEEB: idle".to_owned(),
                    fullscreen: false,
                    ..WindowSettings::default()
                },
                ..CartConfig::default()
            },
            report: None,
        }
    }

    fn tick(&mut self, _ctx: &mut CartCtx<'_>, _dt: Duration) {}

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

geeb_main!(IdleCart, "moe", "notvery", "geeb-idle");
