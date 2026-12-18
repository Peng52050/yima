//! Candidate windows share a long-lived painter. Bound raster/outline storage even across
//! scripts, sizes, and DPI changes, without changing how a glyph is rasterized.

use std::borrow::Cow;
use std::collections::{HashMap, VecDeque};
use std::hash::Hash;

use cosmic_text::{CacheKey, FontSystem, SwashCache, SwashImage};

const IMAGE_BYTES: usize = 2 * 1024 * 1024;
const OUTLINE_BYTES: usize = 1024 * 1024;
const IMAGE_ENTRIES: usize = 2048;
const OUTLINE_ENTRIES: usize = 1024;

pub(super) struct GlyphCache {
    swash: SwashCache,
    images: Budget<CacheKey, SwashImage>,
    outlines: Budget<CacheKey, Box<[zeno::Command]>>,
}

impl GlyphCache {
    pub(super) fn new() -> Self {
        Self {
            swash: SwashCache::new(),
            images: Budget::new(IMAGE_ENTRIES, IMAGE_BYTES),
            outlines: Budget::new(OUTLINE_ENTRIES, OUTLINE_BYTES),
        }
    }

    pub(super) fn clear(&mut self) {
        self.swash = SwashCache::new();
        self.images = Budget::new(IMAGE_ENTRIES, IMAGE_BYTES);
        self.outlines = Budget::new(OUTLINE_ENTRIES, OUTLINE_BYTES);
    }

    pub(super) fn get_image(
        &mut self,
        fonts: &mut FontSystem,
        key: CacheKey,
    ) -> Option<Cow<'_, SwashImage>> {
        self.images.get_or_make(key, || {
            let image = self.swash.get_image_uncached(fonts, key);
            let bytes = image.as_ref().map_or(0, |image| image.data.capacity());
            (image, bytes)
        })
    }

    pub(super) fn get_outline_commands(
        &mut self,
        fonts: &mut FontSystem,
        key: CacheKey,
    ) -> Option<Cow<'_, Box<[zeno::Command]>>> {
        self.outlines.get_or_make(key, || {
            let outline = self.swash.get_outline_commands_uncached(fonts, key);
            let bytes = outline
                .as_ref()
                .map_or(0, |outline| std::mem::size_of_val(&**outline));
            (outline, bytes)
        })
    }
}

/// FIFO eviction (cache hits allocate nothing); count missing glyphs against the entry limit,
/// and count only heap payload against the byte limit. One oversized glyph renders uncached.
struct Budget<K, T> {
    capacity: usize,
    max_bytes: usize,
    bytes: usize,
    values: HashMap<K, (Option<T>, usize)>,
    inserted: VecDeque<K>,
}

impl<K: Copy + Eq + Hash, T: Clone> Budget<K, T> {
    fn new(capacity: usize, max_bytes: usize) -> Self {
        assert_ne!(capacity, 0);
        Self {
            capacity,
            max_bytes,
            bytes: 0,
            values: HashMap::new(),
            inserted: VecDeque::new(),
        }
    }

    fn get_or_make(
        &mut self,
        key: K,
        make: impl FnOnce() -> (Option<T>, usize),
    ) -> Option<Cow<'_, T>> {
        if !self.values.contains_key(&key) {
            let (value, bytes) = make();
            if bytes > self.max_bytes {
                return value.map(Cow::Owned);
            }
            while self.values.len() >= self.capacity || self.bytes > self.max_bytes - bytes {
                let oldest = self.inserted.pop_front().expect("non-empty cache");
                let (_, old_bytes) = self.values.remove(&oldest).expect("oldest is cached");
                self.bytes -= old_bytes;
            }
            self.bytes += bytes;
            self.values.insert(key, (value, bytes));
            self.inserted.push_back(key);
        }
        self.values[&key].0.as_ref().map(Cow::Borrowed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn byte_limit_drops_oldest_and_big_glyph_still_draws() {
        let mut cache = Budget::new(100, 10);
        cache.get_or_make(1, || (Some(vec![1; 4]), 4));
        cache.get_or_make(2, || (Some(vec![2; 4]), 4));
        assert_eq!(
            cache
                .get_or_make(3, || (Some(vec![3; 5]), 5))
                .unwrap()
                .len(),
            5
        );
        assert!(!cache.values.contains_key(&1));
        assert_eq!(cache.bytes, 9);
        assert!(matches!(
            cache.get_or_make(4, || (Some(vec![4; 11]), 11)),
            Some(Cow::Owned(_))
        ));
        assert!(!cache.values.contains_key(&4));
        assert_eq!(cache.bytes, 9);
    }

    #[test]
    fn missing_glyphs_are_cached_but_cannot_grow_without_bound() {
        let mut cache = Budget::<_, Vec<u8>>::new(2, 200);
        assert!(cache.get_or_make(0, || (None, 0)).is_none());
        assert!(
            cache
                .get_or_make(0, || panic!("cache miss was already recorded"))
                .is_none()
        );
        for n in 1..100 {
            cache.get_or_make(n, || (None, 0));
        }
        assert_eq!(cache.values.len(), 2);
        assert_eq!(cache.bytes, 0);
        assert_eq!(cache.inserted.iter().copied().collect::<Vec<_>>(), [98, 99]);
    }

    /// Same key sequence on the previous SwashCache and the bounded cache. Report only the
    /// retained heap payload (not process working set, hash tables or the font file mappings).
    #[test]
    #[ignore = "deterministic multi-size raster replay"]
    fn compare_warm_glyph_payload() {
        use cosmic_text::{CacheKeyFlags, fontdb::Weight};
        let library = crate::fonts::FontLibrary::system("zh-CN").expect("system font");
        let mut fonts = library.font_system("zh-CN");
        let id = fonts.db().faces().next().unwrap().id;
        let mut baseline = SwashCache::new();
        let mut after = GlyphCache::new();
        for size in 14..=48 {
            for glyph in 36..62 {
                for quarter in 0..4 {
                    let (key, _, _) = CacheKey::new(
                        id,
                        glyph,
                        size as f32,
                        (quarter as f32 / 4.0, 0.0),
                        Weight::NORMAL,
                        CacheKeyFlags::empty(),
                    );
                    let old = baseline.get_image(&mut fonts, key);
                    let new = after.get_image(&mut fonts, key);
                    assert_eq!(
                        new.as_ref().map(|image| &image.data),
                        old.as_ref().map(|image| &image.data)
                    );
                    let placement = |image: &SwashImage| {
                        let p = image.placement;
                        (p.left, p.top, p.width, p.height)
                    };
                    assert_eq!(new.as_deref().map(placement), old.as_ref().map(placement));
                    let old_outline = baseline.get_outline_commands(&mut fonts, key);
                    let new_outline = after.get_outline_commands(&mut fonts, key);
                    assert_eq!(
                        new_outline.as_ref().map(|commands| &commands[..]),
                        old_outline
                    );
                }
            }
        }
        let image_before: usize = baseline
            .image_cache
            .values()
            .flatten()
            .map(|image| image.data.capacity())
            .sum();
        let outline_before: usize = baseline
            .outline_command_cache
            .values()
            .flatten()
            .map(|outline| std::mem::size_of_val(&**outline))
            .sum();
        println!(
            "bitmap: {image_before} -> {} bytes; outlines: {outline_before} -> {} bytes",
            after.images.bytes, after.outlines.bytes
        );
        assert!(image_before > after.images.bytes);
        assert!(outline_before > after.outlines.bytes);
    }

    #[test]
    fn cached_glyph_matches_uncached_bitmap_when_font_available() {
        use cosmic_text::{CacheKeyFlags, fontdb::Weight};
        let Ok(library) = crate::fonts::FontLibrary::system("zh-CN") else {
            return;
        };
        let mut fonts = library.font_system("zh-CN");
        let id = fonts.db().faces().next().unwrap().id;
        let (key, _, _) = CacheKey::new(
            id,
            36,
            16.0,
            (0.0, 0.0),
            Weight::NORMAL,
            CacheKeyFlags::empty(),
        );
        let mut cache = GlyphCache::new();
        let reference = cache.swash.get_image_uncached(&mut fonts, key);
        for _ in 0..2 {
            let image = cache.get_image(&mut fonts, key);
            assert_eq!(
                image.as_ref().map(|i| &i.data),
                reference.as_ref().map(|i| &i.data)
            );
        }
    }
}
