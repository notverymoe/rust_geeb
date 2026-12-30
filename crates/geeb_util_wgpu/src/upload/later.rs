//! Handing a texture's larger mip levels to its upload as they're loaded:
//! [`level_channel`].

use std::sync::{
    Arc, Weak,
    atomic::{AtomicUsize, Ordering},
    mpsc,
};

/// Returns the two ends of a channel for the mip levels a texture gets after
/// its upload starts.
///
/// The [`LevelReceiver`] goes to
/// [`TextureUpload::with_later_levels`](crate::TextureUpload::with_later_levels),
/// and the [`LevelSender`] stays with whatever loads the levels, such as a
/// job.
#[must_use]
pub fn level_channel() -> (LevelSender, LevelReceiver) {
    let (sender, receiver) = mpsc::channel();
    let bytes_waiting = Arc::new(AtomicUsize::new(0));
    (LevelSender { sender, bytes_waiting: Arc::downgrade(&bytes_waiting) }, LevelReceiver { receiver, bytes_waiting })
}

/// Sends mip levels to a texture's upload.
///
/// Dropping it before the largest level leaves the texture with those it has,
/// which is what a load that fails part-way does.
#[derive(Debug)]
pub struct LevelSender {
    sender: mpsc::Sender<Vec<u8>>,

    /// The receiver's count of the bytes it hasn't taken. It goes with the
    /// receiver, which the channel only tells when something is sent.
    bytes_waiting: Weak<AtomicUsize>,
}

impl LevelSender {
    /// Sends the next mip level up from the last, packed as the upload's
    /// other data is, and returns whether the upload is still there to take
    /// it.
    #[must_use = "nothing takes the other levels if the upload is gone"]
    pub fn send(&self, level: Vec<u8>) -> bool {
        let Some(bytes_waiting) = self.bytes_waiting.upgrade() else { return false };
        // Before it's sent, or it could be taken off before it's added.
        bytes_waiting.fetch_add(level.len(), Ordering::Relaxed);
        self.sender.send(level).is_ok()
    }

    /// Returns whether the upload is still there to take another level, so that
    /// one isn't loaded for nothing.
    #[must_use]
    pub fn is_wanted(&self) -> bool {
        self.bytes_waiting.strong_count() > 0
    }
}

/// Where a texture's upload gets its larger mip levels from.
#[derive(Debug)]
pub struct LevelReceiver {
    receiver: mpsc::Receiver<Vec<u8>>,

    /// How many bytes have been sent and not taken. The sender holds it
    /// weakly, which tells it that this is still here.
    bytes_waiting: Arc<AtomicUsize>,
}

impl LevelReceiver {
    /// Returns the levels that have been sent and not taken, in order, for
    /// something other than an upload.
    #[must_use]
    pub fn into_levels(self) -> Vec<Vec<u8>> {
        self.receiver.try_iter().collect()
    }

    /// Returns how many bytes of levels have been sent and not taken.
    pub(crate) fn bytes_waiting(&self) -> usize {
        self.bytes_waiting.load(Ordering::Relaxed)
    }

    /// Returns the next level, or `None` if it hasn't been sent yet.
    ///
    /// # Errors
    ///
    /// Returns [`NoMoreLevels`] once it never will be.
    pub(crate) fn try_next(&self) -> Result<Option<Vec<u8>>, NoMoreLevels> {
        match self.receiver.try_recv() {
            Ok(level) => {
                self.bytes_waiting.fetch_sub(level.len(), Ordering::Relaxed);
                Ok(Some(level))
            }
            Err(mpsc::TryRecvError::Empty) => Ok(None),
            Err(mpsc::TryRecvError::Disconnected) => Err(NoMoreLevels),
        }
    }
}

/// The sender is gone, with every level it sent taken.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct NoMoreLevels;
