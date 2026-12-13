//! Fatal error reporting: logging an error, and handing the first one to the
//! cart's report callback.

use std::{cell::Cell, error::Error, fmt::Display, rc::Rc};

use crate::{Cart, cart::CartReport, runtime::Runtime};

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
pub(crate) fn report_fatal_disp_with(report: &Rc<Cell<CartReport>>, message: &(dyn Display + 'static)) {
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
pub(crate) fn report_fatal_err_with(report: &Rc<Cell<CartReport>>, error: &(dyn Error + 'static)) {
    let mut message = error.to_string();
    for source in std::iter::successors(error.source(), |&e| e.source()) {
        message.push_str(": ");
        message.push_str(&source.to_string());
    }
    report_fatal_disp_with(report, &message);
}

#[cfg(test)]
mod tests {
    //! Tests for fatal error reporting: what message the cart's report gets, and
    //! that it only ever gets one.

    use std::{
        cell::{Cell, RefCell},
        fmt::Display,
        rc::Rc,
    };

    use super::{report_fatal_disp_with, report_fatal_err_with};
    use crate::cart::CartReport;

    /// An error with a source, the way wgpu's errors arrive: an outer message,
    /// and the cause behind it.
    #[derive(Debug, thiserror::Error)]
    #[error("couldn't create a suitable GPU device")]
    struct Outer(#[source] Inner);

    /// The cause behind [`Outer`].
    #[derive(Debug, thiserror::Error)]
    #[error("the adapter doesn't support the requested limits")]
    struct Inner;

    /// Returns a report callback, shared as the runtime shares it, and the list
    /// of messages it was called with.
    fn recording_report() -> (Rc<Cell<CartReport>>, Rc<RefCell<Vec<String>>>) {
        let messages = Rc::new(RefCell::new(Vec::new()));
        let sink = Rc::clone(&messages);
        let report: CartReport = Some(Box::new(move |message: &(dyn Display + 'static)| {
            sink.borrow_mut().push(message.to_string());
        }));
        (Rc::new(Cell::new(report)), messages)
    }

    /// The report gets the error followed by each of its sources, so the cart
    /// sees the cause and not just the outermost message.
    #[test]
    fn error_sources_are_joined() {
        let (report, messages) = recording_report();
        report_fatal_err_with(&report, &Outer(Inner));
        assert_eq!(
            *messages.borrow(),
            ["couldn't create a suitable GPU device: the adapter doesn't support the requested limits"]
        );
    }

    /// Only the first fatal error reaches the cart. Later ones, which often
    /// follow from the first, are only logged.
    #[test]
    fn only_the_first_error_is_reported() {
        let (report, messages) = recording_report();
        report_fatal_disp_with(&report, &"first");
        report_fatal_err_with(&report, &Outer(Inner));
        assert_eq!(*messages.borrow(), ["first"]);
    }
}
