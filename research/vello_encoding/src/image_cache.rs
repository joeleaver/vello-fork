// Copyright 2022 the Vello Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use guillotiere::{AllocId, AtlasAllocator, size2};
use peniko::ImageData;
use std::collections::HashMap;
use std::collections::hash_map::Entry;

/// The atlas's first side length. rinch-patch: 256 (upstream 1024). The atlas
/// is an Rgba8 texture, so 1024 held 4 MiB of VRAM from the first frame even
/// for an app that draws no image; 256 holds 256 KiB. rinch draws its glyphs
/// as alpha-mask images here, and a small app's glyphs fit 256 with room left
/// (the rinch mem-probe's `monitor` scene uses 63 KiB of it). A scene that
/// needs more grows it within the same resolve ([`ImageCache::bump_size`]:
/// doubling, the scene's images uploaded again), so a larger need costs one
/// re-upload per doubling, never a frame. With the allocator's 4 MiB blocks
/// this took the monitor scene from 75.3 to 69.7 MiB of VRAM.
const DEFAULT_ATLAS_SIZE: i32 = 256;
const MAX_ATLAS_SIZE: i32 = 8192;
/// How many resolves an image must have gone unused before its atlas space can
/// be taken for an image that does not fit. rinch-patch: 0, i.e. any image the
/// current resolve has not drawn. Atlas writes for a resolve are recorded
/// before the dispatches that read them, after every earlier resolve's
/// commands, so reusing an older image's space is safe, and the atlas then
/// only has to hold one scene's images (upstream: 2, three scenes' worth, so
/// an app that re-encodes its images with new blobs each frame lost them).
const EVICT_AFTER_GENERATIONS: u64 = 0;

#[derive(Default)]
pub struct Images<'a> {
    /// Width of the square image atlas texture.
    pub width: u32,
    /// Height of the square image atlas texture.
    pub height: u32,
    /// Number of resident images evicted during the current resolve pass.
    ///
    /// This is only used for renderer-side debug logging.
    pub evicted: usize,
    /// Images that must be uploaded in the current resolve pass, with atlas locations.
    pub images: &'a [(ImageData, u32, u32)],
}

/// An image's place in the atlas. rinch-patch: it does not keep the image
/// (upstream kept an `ImageData`, so every image the atlas ever drew stayed
/// alive for as long as it was resident, up to 256 MiB of pixels behind an
/// 8192x8192 atlas, freed only with the renderer). The pixels an upload needs
/// come from the image the scene draws, passed to [`ImageCache::get_or_insert`].
struct ResidentImage {
    alloc_id: AllocId,
    x: u32,
    y: u32,
    dirty: bool,
    last_used_generation: u64,
}

pub(crate) struct ImageCache {
    atlas: AtlasAllocator,
    /// Maximum side length for the square image atlas texture.
    max_size: i32,
    /// Monotonic counter for resolve passes, used to track when resident images were last used.
    generation: u64,
    /// Number of resident images evicted during the current resolve pass.
    ///
    /// This is exposed through [`Images::evicted`] for renderer-side debug logging, and also
    /// prevents repeated stale-eviction scans during the same resolve pass.
    evicted_in_resolve: usize,
    /// Map from image blob id to atlas residency. A blob's id is never reused
    /// (peniko takes it from a global counter), so an entry whose blob has
    /// been dropped is never matched again: it only holds atlas space until
    /// [`Self::evict_stale_entries`] or a growth of the atlas takes it.
    map: HashMap<u64, ResidentImage>,
    /// Images that must be uploaded in the current resolve pass, with atlas
    /// locations. rinch-patch: emptied by [`Self::release_uploads`] once the
    /// renderer has recorded the writes, so it holds no image between renders.
    images: Vec<(ImageData, u32, u32)>,
}

impl Default for ImageCache {
    fn default() -> Self {
        Self::new()
    }
}

impl ImageCache {
    pub(crate) fn new() -> Self {
        Self::new_with_sizes(DEFAULT_ATLAS_SIZE, MAX_ATLAS_SIZE)
    }

    fn new_with_sizes(initial_size: i32, max_size: i32) -> Self {
        Self {
            atlas: AtlasAllocator::new(size2(initial_size, initial_size)),
            max_size,
            generation: 0,
            evicted_in_resolve: 0,
            map: HashMap::default(),
            images: Vec::default(),
        }
    }

    pub(crate) fn begin_resolve(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.evicted_in_resolve = 0;
        self.images.clear();
    }

    pub(crate) fn restart_resolve_pass(&mut self) {
        self.images.clear();
        let previous_generation = self.generation.wrapping_sub(1);
        for resident in self.map.values_mut() {
            if resident.last_used_generation == self.generation {
                resident.last_used_generation = previous_generation;
            }
        }
    }

    /// The atlas size with nothing to upload, for a resolve with no images.
    /// rinch-patch: a patch-less scene used to report `Images::default()`
    /// (size 0), which made the renderer replace the persistent atlas texture
    /// with a 1x1 one and the next render replace that with an empty one,
    /// while the cache still believed its resident images were uploaded.
    pub(crate) fn images_without_uploads(&self) -> Images<'_> {
        Images {
            width: self.atlas.size().width as u32,
            height: self.atlas.size().height as u32,
            evicted: 0,
            images: &[],
        }
    }

    pub(crate) fn images(&self) -> Images<'_> {
        Images {
            width: self.atlas.size().width as u32,
            height: self.atlas.size().height as u32,
            evicted: self.evicted_in_resolve,
            images: &self.images,
        }
    }

    /// Drops the uploads [`Self::images`] reported, once the renderer has
    /// recorded them. rinch-patch: they used to stay until the next resolve
    /// that had images, keeping the last uploaded images alive in between.
    pub(crate) fn release_uploads(&mut self) {
        self.images = Vec::new();
    }

    /// Doubles the atlas. rinch-patch: the atlas starts empty at the new size
    /// (upstream repacked every resident image into it, marked each dirty, and
    /// re-uploaded it from the pixels the entry kept). The renderer replaces
    /// the atlas texture with an empty one of the new size, so every image had
    /// to be uploaded again anyway: the current scene's images are, as the
    /// resolver restarts its pass over them, and any other image is uploaded
    /// when a later scene draws it, at the same cost as a dirty one.
    pub(crate) fn bump_size(&mut self) -> bool {
        let new_size = self.atlas.size().width * 2;
        if new_size > self.max_size {
            return false;
        }
        self.evicted_in_resolve += self.map.len();
        self.atlas = AtlasAllocator::new(size2(new_size, new_size));
        self.map.clear();
        self.images.clear();
        true
    }

    pub(crate) fn get_or_insert(&mut self, image: &ImageData) -> Option<(u32, u32)> {
        match self.map.entry(image.data.id()) {
            Entry::Occupied(mut occupied) => {
                let resident = occupied.get_mut();
                let xy = (resident.x, resident.y);
                if resident.last_used_generation != self.generation {
                    resident.last_used_generation = self.generation;
                    if resident.dirty {
                        // The same blob id is the same bytes: a `Blob` is
                        // immutable, and its id is never given to another.
                        self.images.push((image.clone(), resident.x, resident.y));
                    }
                }
                Some(xy)
            }
            Entry::Vacant(vacant) => {
                let alloc = self
                    .atlas
                    .allocate(size2(image.width as _, image.height as _))?;
                let x = alloc.rectangle.min.x as u32;
                let y = alloc.rectangle.min.y as u32;
                let resident = ResidentImage {
                    alloc_id: alloc.id,
                    x,
                    y,
                    dirty: true,
                    last_used_generation: self.generation,
                };
                self.images.push((image.clone(), x, y));
                vacant.insert(resident);
                Some((x, y))
            }
        }
    }

    pub(crate) fn finish_resolve(&mut self) {
        for resident in self.map.values_mut() {
            if resident.last_used_generation == self.generation {
                resident.dirty = false;
            }
        }
    }

    pub(crate) fn mark_dirty(&mut self, image: &ImageData) {
        if let Some(resident) = self.map.get_mut(&image.data.id()) {
            resident.dirty = true;
        }
    }

    pub(crate) fn can_fit_image(&self, image: &ImageData) -> bool {
        image.width <= self.atlas.size().width as u32
            && image.height <= self.atlas.size().height as u32
    }

    pub(crate) fn evict_stale_entries(&mut self) -> bool {
        if self.evicted_in_resolve != 0 {
            return false;
        }
        let Some(stale_before) = self.generation.checked_sub(EVICT_AFTER_GENERATIONS) else {
            return false;
        };
        for (_id, resident) in self
            .map
            .extract_if(|_, resident| resident.last_used_generation < stale_before)
        {
            self.atlas.deallocate(resident.alloc_id);
            self.evicted_in_resolve += 1;
        }
        self.evicted_in_resolve != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use peniko::{Blob, ImageAlphaType, ImageFormat};
    use std::sync::Arc;

    fn image(id_byte: u8, width: u32, height: u32) -> ImageData {
        let len = (width * height * 4) as usize;
        ImageData {
            data: Blob::new(Arc::new(vec![id_byte; len])),
            format: ImageFormat::Rgba8,
            width,
            height,
            alpha_type: ImageAlphaType::Alpha,
        }
    }

    #[test]
    fn the_first_atlas_is_256_and_grows_to_the_maximum() {
        let mut cache = ImageCache::new();
        assert_eq!(cache.atlas.size().width, 256);
        assert_eq!(cache.images_without_uploads().width, 256);
        // A 300x300 image does not fit the first atlas; one doubling takes it.
        let big = image(1, 300, 300);
        cache.begin_resolve();
        assert!(!cache.can_fit_image(&big));
        assert!(cache.get_or_insert(&big).is_none());
        assert!(cache.bump_size());
        assert_eq!(cache.atlas.size().width, 512);
        assert!(cache.get_or_insert(&big).is_some());
        // Doubling stops at MAX_ATLAS_SIZE.
        while cache.bump_size() {}
        assert_eq!(cache.atlas.size().width, MAX_ATLAS_SIZE);
    }

    #[test]
    fn atlas_size_persists_after_growth() {
        let mut cache = ImageCache::new_with_sizes(16, 64);
        assert_eq!(cache.atlas.size().width, 16);
        assert!(cache.bump_size());
        assert_eq!(cache.atlas.size().width, 32);
        cache.begin_resolve();
        assert_eq!(cache.atlas.size().width, 32);
    }

    #[test]
    fn resident_entries_are_reused_across_resolves() {
        let mut cache = ImageCache::new_with_sizes(32, 64);
        let image = image(7, 8, 8);

        cache.begin_resolve();
        let first = cache.get_or_insert(&image).unwrap();
        assert_eq!(cache.images.len(), 1);
        cache.finish_resolve();

        cache.begin_resolve();
        let second = cache.get_or_insert(&image).unwrap();
        assert_eq!(first, second);
        assert_eq!(cache.images.len(), 0);
        assert_eq!(cache.map.len(), 1);
    }

    #[test]
    fn marked_dirty_resident_entries_are_uploaded_again() {
        let mut cache = ImageCache::new_with_sizes(32, 64);
        let image = image(7, 8, 8);

        cache.begin_resolve();
        let first = cache.get_or_insert(&image).unwrap();
        cache.finish_resolve();

        cache.mark_dirty(&image);
        cache.begin_resolve();
        let second = cache.get_or_insert(&image).unwrap();
        assert_eq!(first, second);
        assert_eq!(cache.images.len(), 1);
        assert_eq!(cache.images[0].0.data.id(), image.data.id());
        assert_eq!((cache.images[0].1, cache.images[0].2), first);
        cache.finish_resolve();

        cache.begin_resolve();
        assert_eq!(cache.get_or_insert(&image), Some(first));
        assert_eq!(cache.images.len(), 0);
    }

    #[test]
    fn marked_dirty_unused_entries_stay_dirty() {
        let mut cache = ImageCache::new_with_sizes(32, 64);
        let image = image(7, 8, 8);

        cache.begin_resolve();
        let xy = cache.get_or_insert(&image).unwrap();
        cache.finish_resolve();

        cache.mark_dirty(&image);
        cache.begin_resolve();
        cache.finish_resolve();

        cache.begin_resolve();
        assert_eq!(cache.get_or_insert(&image), Some(xy));
        assert_eq!(cache.images.len(), 1);
    }

    #[test]
    fn stale_entries_can_be_evicted_under_pressure() {
        let mut cache = ImageCache::new_with_sizes(16, 16);
        let image_a = image(1, 10, 10);
        let image_b = image(2, 10, 10);

        cache.begin_resolve();
        assert!(cache.get_or_insert(&image_a).is_some());

        cache.begin_resolve();

        cache.begin_resolve();
        cache.begin_resolve();
        assert!(cache.get_or_insert(&image_b).is_none());
        assert!(cache.evict_stale_entries());
        assert!(cache.get_or_insert(&image_b).is_some());
        assert!(!cache.map.contains_key(&image_a.data.id()));
    }

    #[test]
    fn stale_entries_are_evicted_at_most_once_per_resolve() {
        let mut cache = ImageCache::new_with_sizes(32, 32);
        let image_a = image(1, 8, 8);
        let image_b = image(2, 8, 8);

        cache.begin_resolve();
        assert!(cache.get_or_insert(&image_a).is_some());
        cache.finish_resolve();

        cache.begin_resolve();
        assert!(cache.get_or_insert(&image_b).is_some());
        cache.finish_resolve();

        cache.begin_resolve();
        cache.begin_resolve();
        cache.begin_resolve();

        assert!(cache.evict_stale_entries());
        assert!(!cache.evict_stale_entries());
    }

    /// rinch-patch: an image the previous resolve drew, and this one does
    /// not, gives up its space to one that does not fit otherwise.
    #[test]
    fn an_image_unused_by_this_resolve_is_evicted_under_pressure() {
        let mut cache = ImageCache::new_with_sizes(16, 16);
        let image_a = image(1, 12, 12);
        let image_b = image(2, 12, 12);

        cache.begin_resolve();
        assert!(cache.get_or_insert(&image_a).is_some());
        cache.finish_resolve();

        cache.begin_resolve();
        assert!(cache.get_or_insert(&image_b).is_none());
        assert!(cache.evict_stale_entries());
        assert!(cache.get_or_insert(&image_b).is_some());
        assert!(!cache.map.contains_key(&image_a.data.id()));
    }

    /// rinch-patch: a resolve with no images reports the atlas as it is,
    /// with nothing to upload, so the renderer keeps the atlas texture.
    #[test]
    fn a_resolve_without_images_keeps_the_atlas_size() {
        let mut cache = ImageCache::new_with_sizes(16, 64);
        cache.begin_resolve();
        assert!(cache.get_or_insert(&image(1, 12, 12)).is_some());
        cache.finish_resolve();
        let images = cache.images_without_uploads();
        assert_eq!((images.width, images.height), (16, 16));
        assert!(images.images.is_empty());
    }

    #[test]
    fn failed_growth_leaves_existing_residency_unchanged() {
        let mut cache = ImageCache::new_with_sizes(16, 16);
        let image = image(1, 12, 12);

        cache.begin_resolve();
        let xy = cache.get_or_insert(&image).unwrap();

        assert!(!cache.bump_size());
        assert_eq!(cache.atlas.size().width, 16);
        assert_eq!(cache.get_or_insert(&image), Some(xy));
        assert_eq!(cache.map.len(), 1);
    }

    /// rinch-patch: a grown atlas starts empty (its texture does), and an
    /// image is uploaded again from the image drawn, as a new one.
    #[test]
    fn growth_empties_the_atlas() {
        let mut cache = ImageCache::new_with_sizes(16, 64);
        let image_a = image(1, 12, 12);
        cache.begin_resolve();
        assert!(cache.get_or_insert(&image_a).is_some());
        cache.finish_resolve();

        assert!(cache.bump_size());
        assert_eq!(cache.atlas.size().width, 32);
        assert!(cache.map.is_empty());
        assert!(cache.images.is_empty());
        assert_eq!(cache.images().evicted, 1);

        cache.begin_resolve();
        assert!(cache.get_or_insert(&image_a).is_some());
        assert_eq!(cache.images.len(), 1);
        assert_eq!(cache.images[0].0.data.id(), image_a.data.id());
    }

    /// rinch-patch: the cache keeps no image it drew: neither in its
    /// residency nor, after `release_uploads`, in its uploads; resident,
    /// marked dirty and drawn again, the image is uploaded from the one drawn.
    #[test]
    fn the_cache_holds_no_pixels() {
        let pixels = Arc::new(vec![3_u8; 8 * 8 * 4]);
        let drawn = |pixels: &Arc<Vec<u8>>| ImageData {
            data: Blob::new(pixels.clone()),
            format: ImageFormat::Rgba8,
            width: 8,
            height: 8,
            alpha_type: ImageAlphaType::Alpha,
        };
        let mut cache = ImageCache::new_with_sizes(32, 64);
        let image = drawn(&pixels);
        cache.begin_resolve();
        let xy = cache.get_or_insert(&image).unwrap();
        cache.finish_resolve();
        cache.release_uploads();
        drop(image);
        assert_eq!(Arc::strong_count(&pixels), 1, "the atlas kept the pixels");

        // Another image over the same pixels is another blob: a new entry.
        let again = drawn(&pixels);
        cache.mark_dirty(&again);
        cache.begin_resolve();
        assert_ne!(cache.get_or_insert(&again), None);
        assert_eq!(cache.map.len(), 2);
        assert_eq!(cache.images.len(), 1);
        cache.finish_resolve();
        cache.release_uploads();

        // The same blob marked dirty uploads the image passed in.
        cache.mark_dirty(&again);
        cache.begin_resolve();
        let again_xy = cache.get_or_insert(&again).unwrap();
        assert_ne!(again_xy, xy);
        assert_eq!(cache.images.len(), 1);
        assert_eq!(cache.images[0].0.data.id(), again.data.id());
        cache.finish_resolve();
        cache.release_uploads();
        drop(again);
        assert_eq!(Arc::strong_count(&pixels), 1);
    }
}
