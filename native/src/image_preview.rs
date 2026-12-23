use std::{collections::VecDeque, io::Cursor, path::Path, sync::Arc};

use gpui::{Context, RenderImage, SharedString, Task, Window};
use image::{DynamicImage, Frame, ImageDecoder, ImageError, ImageFormat, ImageReader, Limits};
use pecker::{
    diff::{ChangeStatus, ChangedFile},
    domain::ObjectId,
    vcs::git::GitBackend,
};

const MAX_BLOB_BYTES: usize = 16 * 1024 * 1024;
const MAX_PIXELS: u64 = 16 * 1024 * 1024;
const THUMBNAIL_EDGE: u32 = 512;
const CACHE_CAPACITY: usize = 32;

#[derive(Clone, PartialEq, Eq)]
pub struct Source {
    revision: ObjectId,
    path: String,
    format: ImageFormat,
}

#[derive(Clone)]
pub struct Sources {
    before: Option<Source>,
    after: Option<Source>,
}

impl Sources {
    pub fn new(file: &ChangedFile, base: &ObjectId, head: &ObjectId) -> Option<Self> {
        let source = |revision: &ObjectId, path: &str| {
            let format = ImageFormat::from_extension(Path::new(path).extension()?)?;
            matches!(
                format,
                ImageFormat::Png
                    | ImageFormat::Jpeg
                    | ImageFormat::Ico
                    | ImageFormat::Gif
                    | ImageFormat::WebP
                    | ImageFormat::Bmp
                    | ImageFormat::Tiff
            )
            .then(|| Source {
                revision: revision.clone(),
                path: path.to_owned(),
                format,
            })
        };
        let before = (file.status != ChangeStatus::Added)
            .then(|| source(base, file.previous_path.as_deref().unwrap_or(&file.path)))
            .flatten();
        let after = (file.status != ChangeStatus::Deleted)
            .then(|| source(head, &file.path))
            .flatten();
        (before.is_some() || after.is_some()).then_some(Self { before, after })
    }

    pub fn sides(&self) -> impl Iterator<Item = (&'static str, &Source)> {
        [
            self.before.as_ref().map(|source| ("Before", source)),
            self.after.as_ref().map(|source| ("After", source)),
        ]
        .into_iter()
        .flatten()
    }
}

#[derive(Clone)]
pub struct Thumbnail {
    pub image: Arc<RenderImage>,
    pub width: u32,
    pub height: u32,
}

type Preview = Result<Thumbnail, SharedString>;

enum Entry {
    Loading { _task: Task<()> },
    Ready(Preview),
}

pub struct Cache {
    repository: Arc<Path>,
    entries: VecDeque<(Source, Entry)>,
}

impl Cache {
    pub fn new(repository: &str) -> Self {
        Self {
            repository: Arc::from(Path::new(repository)),
            entries: VecDeque::new(),
        }
    }

    // Called only for mounted image rows. Both panes share this bounded cache.
    pub fn get(
        &mut self,
        source: &Source,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Preview> {
        if let Some(index) = self.entries.iter().position(|(key, _)| key == source) {
            let entry = self.entries.remove(index).unwrap();
            let result = match &entry.1 {
                Entry::Ready(result) => Some(result.clone()),
                Entry::Loading { .. } => None,
            };
            self.entries.push_back(entry);
            return result;
        }
        if self.entries.len() == CACHE_CAPACITY
            && let Some((_, Entry::Ready(Ok(thumbnail)))) = self.entries.pop_front()
        {
            cx.drop_image(thumbnail.image, Some(window));
        }
        let request = source.clone();
        let repository = self.repository.clone();
        let task = cx.spawn(async move |cache, cx| {
            let result = cx
                .background_executor()
                .spawn({
                    let request = request.clone();
                    async move { load(&repository, &request) }
                })
                .await;
            let _ = cache.update(cx, |cache, cx| {
                if let Some((_, entry)) = cache.entries.iter_mut().find(|(key, _)| *key == request)
                {
                    *entry = Entry::Ready(result);
                    cx.notify();
                }
            });
        });
        self.entries
            .push_back((source.clone(), Entry::Loading { _task: task }));
        None
    }
}

fn load(repository: &Path, source: &Source) -> Preview {
    let bytes = GitBackend
        .bounded_blob(repository, &source.revision, &source.path, MAX_BLOB_BYTES)
        .map_err(|_| "Could not read the committed image")?
        .ok_or("Image is too large to preview")?;
    decode(&bytes, source.format).map_err(|error| match error {
        ImageError::Limits(_) => "Image is too large to preview".into(),
        _ => "Could not decode this image".into(),
    })
}

fn decode(bytes: &[u8], format: ImageFormat) -> image::ImageResult<Thumbnail> {
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    let mut limits = Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(MAX_PIXELS * 8);
    reader.limits(limits);
    let mut decoder = reader.into_decoder()?;
    let (width, height) = decoder.dimensions();
    if u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err(ImageError::Limits(image::error::LimitError::from_kind(
            image::error::LimitErrorKind::DimensionError,
        )));
    }
    let orientation = decoder.orientation()?;
    let mut image = DynamicImage::from_decoder(decoder)?;
    image.apply_orientation(orientation);
    let (width, height) = (image.width(), image.height());
    if width.max(height) > THUMBNAIL_EDGE {
        image = image.thumbnail(THUMBNAIL_EDGE, THUMBNAIL_EDGE);
    }
    let mut pixels = image.into_rgba8();
    // GPUI's RenderImage expects BGRA, not the decoder's RGBA.
    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Ok(Thumbnail {
        image: Arc::new(RenderImage::new([Frame::new(pixels)])),
        width,
        height,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage};
    use pecker::vcs::{ReviewRequest, VcsBackend};
    use std::{fs, process::Command};

    fn raster(format: ImageFormat, width: u32, height: u32, color: [u8; 3]) -> Vec<u8> {
        let image = DynamicImage::from(RgbImage::from_pixel(width, height, Rgb(color)));
        let image = if format == ImageFormat::Ico {
            DynamicImage::from(image.into_rgba8())
        } else {
            image
        };
        let mut bytes = Cursor::new(Vec::new());
        image.write_to(&mut bytes, format).unwrap();
        bytes.into_inner()
    }

    #[test]
    fn supported_formats_decode_to_bgra_previews() {
        for format in [
            ImageFormat::Png,
            ImageFormat::Jpeg,
            ImageFormat::Ico,
            ImageFormat::Gif,
            ImageFormat::WebP,
            ImageFormat::Bmp,
            ImageFormat::Tiff,
        ] {
            let thumbnail = decode(&raster(format, 12, 8, [240, 16, 32]), format).unwrap();
            assert_eq!((thumbnail.width, thumbnail.height), (12, 8), "{format:?}");
            let pixels = thumbnail.image.as_bytes(0).unwrap();
            assert_eq!(pixels.len(), 12 * 8 * 4);
            assert!(pixels[0] < 48 && pixels[2] > 224, "{format:?}: {pixels:?}");
            assert_eq!(pixels[3], 255);
        }
    }

    #[test]
    fn thumbnails_preserve_aspect_ratio_and_reject_invalid_images() {
        let format = ImageFormat::Png;
        let image = decode(&raster(format, 1024, 512, [10, 20, 30]), format).unwrap();
        assert_eq!((image.width, image.height), (1024, 512));
        assert_eq!(image.image.as_bytes(0).unwrap().len(), 512 * 256 * 4);
        assert!(decode(b"not an image", format).is_err());
        assert!(matches!(
            decode(&raster(format, 8193, 1, [0; 3]), format),
            Err(ImageError::Limits(_))
        ));
    }

    #[test]
    fn preview_sides_read_pinned_blobs_for_modifications_renames_additions_and_deletions() {
        let directory = tempfile::tempdir().unwrap();
        let repo = directory.path();
        let git = |args: &[&str]| {
            let output = Command::new("git")
                .arg("-C")
                .arg(repo)
                .args(args)
                .output()
                .unwrap();
            assert!(output.status.success(), "{:?}", output.stderr);
        };
        let write = |path, format, width, color| {
            fs::write(repo.join(path), raster(format, width, 8, color)).unwrap();
        };
        git(&["init", "-b", "main"]);
        git(&["config", "user.name", "Pecker Test"]);
        git(&["config", "user.email", "pecker@example.test"]);
        write("modified.PNG", ImageFormat::Png, 20, [233, 4, 12]);
        write("old name.ico", ImageFormat::Ico, 16, [5, 12, 222]);
        write("deleted.jpg", ImageFormat::Jpeg, 14, [24, 8, 194]);
        git(&["add", "--all"]);
        git(&["commit", "-m", "base"]);
        write("modified.PNG", ImageFormat::Png, 30, [12, 194, 7]);
        fs::rename(repo.join("old name.ico"), repo.join("new name.ico")).unwrap();
        fs::remove_file(repo.join("deleted.jpg")).unwrap();
        write("added.bmp", ImageFormat::Bmp, 28, [71, 44, 9]);
        git(&["add", "--all"]);
        git(&["commit", "-m", "images"]);
        let snapshot = GitBackend
            .snapshot(&ReviewRequest {
                repository: repo.into(),
                base: "HEAD~1".into(),
                head: "HEAD".into(),
            })
            .unwrap();
        let base = snapshot.range.merge_base_oid;
        let head = snapshot.range.tip_oid;
        // A later commit and a dirty working copy must not leak into the preview.
        write("modified.PNG", ImageFormat::Png, 50, [2, 3, 4]);
        git(&["commit", "-am", "later"]);
        write("modified.PNG", ImageFormat::Png, 60, [2, 3, 4]);
        let files = GitBackend.diff_files(repo, &base, &head).unwrap();
        assert_eq!(files.len(), 4);
        for file in files {
            let expected: &[(&str, u32)] = match file.file.path.as_str() {
                "added.bmp" => &[("After", 28)],
                "deleted.jpg" => &[("Before", 14)],
                "modified.PNG" => &[("Before", 20), ("After", 30)],
                "new name.ico" => &[("Before", 16), ("After", 16)],
                path => panic!("unexpected changed file: {path}"),
            };
            let sources = Sources::new(&file.file, &base, &head).unwrap();
            let actual = sources
                .sides()
                .map(|(label, source)| (label, load(repo, source).unwrap().width))
                .collect::<Vec<_>>();
            assert_eq!(actual, expected, "{}", file.file.path);
        }
        assert!(
            GitBackend
                .bounded_blob(repo, &head, "modified.PNG", 32)
                .unwrap()
                .is_none()
        );
    }
}
