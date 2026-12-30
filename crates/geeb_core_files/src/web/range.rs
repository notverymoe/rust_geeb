//! Reading part of a file over HTTP: what to ask for, and what the server
//! says it sent.
//!
//! They're compiled for tests on every target too, so their tests run
//! natively.

use std::ops::Range;

/// Returns the `Range` header's value that asks for `range`, which isn't
/// empty.
///
/// An end past what a JavaScript number holds exactly is left open, which asks
/// for the rest of the file, since not every server reads a number that large.
pub(crate) fn range_header(range: &Range<u64>) -> String {
    const MAX_SAFE_INTEGER: u64 = (1 << 53) - 1;

    if range.end > MAX_SAFE_INTEGER {
        format!("bytes={}-", range.start)
    } else {
        // HTTP's last byte is included.
        format!("bytes={}-{}", range.start, range.end - 1)
    }
}

/// What a `Content-Range` header says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ContentRange {
    /// Which bytes the response holds, or `None` for an answer that the asked
    /// range is past the end.
    pub(crate) sent: Option<Range<u64>>,

    /// The whole file's length.
    pub(crate) file_length: u64,
}

impl ContentRange {
    /// Reads the header's value, such as `bytes 0-99/1234` or `bytes */1234`.
    /// `None` if it's anything else, or leaves the file's length out.
    pub(crate) fn parse(value: &str) -> Option<Self> {
        let (sent, file_length) = value.trim().strip_prefix("bytes ")?.split_once('/')?;
        let file_length = file_length.parse().ok()?;
        if sent == "*" {
            return Some(Self { sent: None, file_length });
        }
        let (first, last) = sent.split_once('-')?;
        let sent = first.parse().ok()?..last.parse::<u64>().ok()?.checked_add(1)?;
        (sent.start < sent.end && sent.end <= file_length).then_some(Self { sent: Some(sent), file_length })
    }

    /// Returns whether the response starts where `asked` does, and holds all
    /// of it that the file has. A server may send something else.
    pub(crate) fn covers(&self, asked: &Range<u64>) -> bool {
        let end = asked.end.min(self.file_length);
        self.sent.as_ref().is_some_and(|sent| sent.start == asked.start && sent.end >= end)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_range_is_asked_for_with_its_last_byte() {
        assert_eq!(range_header(&(0..1)), "bytes=0-0");
        assert_eq!(range_header(&(448..312_085)), "bytes=448-312084");
        assert_eq!(range_header(&(10..u64::MAX)), "bytes=10-");
        assert_eq!(range_header(&(0..(1 << 53) - 1)), "bytes=0-9007199254740990");
        assert_eq!(range_header(&(0..1 << 53)), "bytes=0-");
    }

    #[test]
    fn a_content_range_gives_what_was_sent_and_the_length() {
        let parse = ContentRange::parse;
        assert_eq!(parse("bytes 0-99/1234"), Some(ContentRange { sent: Some(0..100), file_length: 1234 }));
        assert_eq!(parse("bytes */1234"), Some(ContentRange { sent: None, file_length: 1234 }));
        for bad in ["", "bytes 0-99/*", "bytes 5-4/10", "bytes 0-10/10", "items 0-1/2", "bytes 0/2"] {
            assert_eq!(parse(bad), None, "{bad:?}");
        }
        let last = u64::MAX;
        assert_eq!(parse(&format!("bytes 0-{last}/{last}")), None);
    }

    #[test]
    fn only_what_was_asked_for_counts() {
        let sent = |value| ContentRange::parse(value).expect("it's a valid header");
        assert!(sent("bytes 0-99/1000").covers(&(0..100)));
        assert!(sent("bytes 0-999/1000").covers(&(0..100)), "more is fine");
        assert!(sent("bytes 900-999/1000").covers(&(900..2000)), "the file ends there");
        assert!(!sent("bytes 0-49/1000").covers(&(0..100)), "less isn't");
        assert!(!sent("bytes 0-999/1000").covers(&(10..100)), "nor is starting elsewhere");
        assert!(!sent("bytes */1000").covers(&(0..100)));
    }
}
