use geeb_core_files::path::Path;
#[cfg(feature = "basisu")]
use geeb_core_files::path::PathBuf;

use crate::error::ImageId;

/// Where an image's file comes from. Its format is recognised from its first bytes, whatever its name.
#[derive(Debug, Clone, Copy)]
pub enum ImageSource<'a> {
    /// A whole file already in memory, such as one the cart made or built in.
    Bytes(&'a [u8]),

    /// A file to read through the cart's files.
    Path(&'a Path),
}

impl ImageSource<'_> {
    /// Returns the image's name for an error, where it's the `index`th of its load.
    pub(crate) fn id(self, index: usize) -> ImageId {
        let path = match self {
            ImageSource::Path(path) => Some(path.to_relative_path_buf()),
            ImageSource::Bytes(_) => None,
        };
        ImageId { index, path }
    }
}

/// A copy of an [`ImageSource`], for a load that outlives what it was given.
#[cfg(feature = "basisu")]
pub(crate) enum OwnedImageSource {
    Bytes(Vec<u8>),
    Path(PathBuf),
}

#[cfg(feature = "basisu")]
impl From<ImageSource<'_>> for OwnedImageSource {
    fn from(source: ImageSource<'_>) -> Self {
        match source {
            ImageSource::Bytes(bytes) => Self::Bytes(bytes.to_vec()),
            ImageSource::Path(path) => Self::Path(path.to_relative_path_buf()),
        }
    }
}

#[cfg(feature = "basisu")]
impl OwnedImageSource {
    /// Returns it as a load takes it.
    pub(crate) fn borrow(&self) -> ImageSource<'_> {
        match self {
            Self::Bytes(bytes) => ImageSource::Bytes(bytes),
            Self::Path(path) => ImageSource::Path(path),
        }
    }
}

pub(crate) struct ImageSources<'a> {
    data: [ImageSource<'a>; 4],
    len: usize,
}

impl<'a> ImageSources<'a> {
    pub(crate) const fn new<const N: usize>(data_in: [ImageSource<'a>; N]) -> Self {
        const { assert!(N >= 1 && N <= 4, "a load takes 1 to 4 images") };
        Self::try_new(&data_in).expect("the number was checked as it was compiled")
    }

    /// Returns the images, or `None` if there aren't one to four.
    pub(crate) const fn try_new(data_in: &[ImageSource<'a>]) -> Option<Self> {
        let len = data_in.len();
        if len < 1 || len > 4 {
            return None;
        }
        let mut data: [ImageSource<'a>; 4] = [const { ImageSource::Bytes(&[]) }; 4];
        let mut i = 0;
        while i < len {
            data[i] = data_in[i];
            i += 1;
        }
        Some(Self { data, len })
    }

    /// Returns the initialised images as a slice.
    pub(crate) fn as_slice(&self) -> &[ImageSource<'a>] {
        &self.data[..self.len]
    }

    /// Returns the `index`th image's name, for an error.
    pub(crate) fn id(&self, index: usize) -> ImageId {
        self.as_slice()[index].id(index)
    }

    /// Returns an iterator over the initialised images.
    pub(crate) fn iter(&self) -> std::slice::Iter<'_, ImageSource<'a>> {
        self.as_slice().iter()
    }
}

impl<'s, 'a> IntoIterator for &'s ImageSources<'a> {
    type Item = &'s ImageSource<'a>;
    type IntoIter = std::slice::Iter<'s, ImageSource<'a>>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_load_has_one_to_four_images() {
        let images = [ImageSource::Bytes(b"image"); 5];
        for count in 0..=5 {
            let sources = ImageSources::try_new(&images[..count]);
            let found = sources.map(|sources| (&sources).into_iter().count());
            assert_eq!(found, (1..=4).contains(&count).then_some(count));
        }
    }

    #[test]
    fn an_image_is_named_by_its_place_and_its_path_if_it_has_one() {
        let path = Path::new("/data/door.png");
        let sources = ImageSources::new([ImageSource::Bytes(b""), ImageSource::Path(path)]);
        assert_eq!(sources.id(0), ImageId { index: 0, path: None });
        assert_eq!(sources.id(1), ImageId { index: 1, path: Some(path.to_relative_path_buf()) });
    }
}
