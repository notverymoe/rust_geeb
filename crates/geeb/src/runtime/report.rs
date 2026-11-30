//! Fatal error reporting: logging an error, and handing the first one to the
//! cart's report callback.

use std::{cell::Cell, error::Error, fmt::Display, rc::Rc};

use crate::{Cart, cart::CartReport, runtime::Runtime};

#[cfg(test)]
mod tests;

impl<T: Cart + 'static> Runtime<T> {

    /// Reports a fatal error, with its sources, and marks the runtime failed.
    pub(super) fn report_fatal_err(&mut self, err: &(dyn Error + 'static)) {
        report_fatal_err_with(&self.report, err);
        self.failed = true;
    }

    /// Reports a fatal message and marks the runtime failed.
    pub(super) fn report_fatal_disp(&mut self, err: &(dyn Display + 'static)) {
        report_fatal_disp_with(&self.report, err);
        self.failed = true;
    }

}

/// Logs a fatal error message, and passes it to the cart's report callback
/// if it hasn't been called yet.
///
/// This takes the report rather than the runtime, so it can be used while
/// other parts of the runtime are borrowed, and before the runtime exists.
pub(crate) fn report_fatal_disp_with(
    report: &Rc<Cell<CartReport>>,
    message: &(dyn Display + 'static),
) {
    log::error!("fatal error: {message}");
    if let Some(report) = report.take() {
        report(message);
    }
}

/// Logs a fatal error and passes it to the cart's report callback, like
/// [`report_fatal_disp_with`].
///
/// The message is the error followed by each of its sources, separated by
/// `": "`.
pub(crate) fn report_fatal_err_with(
    report: &Rc<Cell<CartReport>>,
    error: &(dyn Error + 'static),
) {
    let mut message = error.to_string();
    for source in std::iter::successors(error.source(), |&e| e.source()) {
        message.push_str(": ");
        message.push_str(&source.to_string());
    }
    report_fatal_disp_with(report, &message);
}
