//! The entry point that starts a cart.

/// Defines the program's `main` function, which runs the given cart.
///
/// Use it once, at the root of the binary:
///
/// ```ignore
/// geeb::geeb_main!(MyCart);
/// ```
///
/// `main` calls the cart's [`prepare`](crate::Cart::prepare), installs GEEB's
/// logger unless the cart installed its own, and runs the event loop until
/// GEEB exits. Fatal errors are logged and passed to the cart's
/// [`CartReport`](crate::CartReport) rather than panicking. On web, it first
/// installs a panic hook that writes to the browser console, and checks that
/// the page can use WebGPU.
#[macro_export]
macro_rules! geeb_main {
    ($cart:ty) => {
        fn main() {
            $crate::entry::__private::run::<$cart>(::core::module_path!())
        }
    };
}

/// Implementation details of [`geeb_main!`](crate::geeb_main). Not part of
/// the public API.
#[doc(hidden)]
pub mod __private {
    use crate::{
        Cart,
        cart::PreparedCart,
        runtime::{CartState, Runtime, report_fatal_err_with},
    };
    use std::{cell::Cell, rc::Rc};

    /// Prepares the cart `T` and runs GEEB until it exits. `cart_module` is
    /// the module `geeb_main!` was invoked in, which names the cart's crate
    /// for its log level.
    pub fn run<T: Cart + 'static>(cart_module: &'static str) {
        #[cfg(all(target_family = "wasm", target_os = "unknown"))]
        crate::logger::install_panic_hook();

        let PreparedCart { init, config, report } = T::prepare();
        crate::logger::install_logger(cart_module);

        let report = Rc::new(Cell::new(report));
        let init = CartState::NotReady(init);

        #[cfg(all(target_family = "wasm", target_os = "unknown"))]
        if let Err(e) = check_webgpu() {
            report_fatal_err_with(&report, &e);
            return;
        }

        let result = Runtime::start(init, config, Rc::clone(&report));

        if let Err(e) = result {
            report_fatal_err_with(&report, &e);
        }
    }

    /// Why WebGPU can't be used in this page.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
    #[cfg(all(target_family = "wasm", target_os = "unknown"))]
    pub enum WebGpuUnavailable {
        /// WebGPU is only exposed to secure contexts: HTTPS, or `localhost`.
        #[error("WebGPU needs a secure page: serve it over HTTPS or from localhost")]
        InsecureContext,

        /// The browser doesn't expose WebGPU, or has it switched off.
        #[error("this browser doesn't have WebGPU enabled (Firefox on Linux: set dom.webgpu.enabled in about:config)")]
        Disabled,
    }

    /// Checks that the page can use WebGPU, before any surface is created.
    #[cfg(all(target_family = "wasm", target_os = "unknown"))]
    fn check_webgpu() -> Result<(), WebGpuUnavailable> {
        let Some(window) = web_sys::window() else {
            return Err(WebGpuUnavailable::Disabled);
        };
        if !window.is_secure_context() {
            return Err(WebGpuUnavailable::InsecureContext);
        }
        let gpu = js_sys::Reflect::get(&window.navigator(), &wasm_bindgen::JsValue::from_str("gpu"));
        match gpu {
            Ok(gpu) if !gpu.is_undefined() => Ok(()),
            _ => Err(WebGpuUnavailable::Disabled),
        }
    }
}
