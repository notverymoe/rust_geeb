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
