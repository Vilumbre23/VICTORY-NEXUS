//! Resolve shader storage paths without creating directories or moving cache files.

use std::{io, path::Path};

/// A newly selected cache may not exist. Resolve its nearest existing ancestor
/// before comparing with the existing shader pack, including Windows junctions.
pub(crate) fn overlap(cache: &Path, replacements: &Path) -> io::Result<bool> {
    let existing = cache.ancestors().find(|part| part.exists())
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "Cache drive does not exist"))?;
    let tail = cache.strip_prefix(existing).map_err(io::Error::other)?;
    let cache = existing.canonicalize()?.join(tail);
    let replacements = replacements.canonicalize()?;
    Ok(cache.starts_with(&replacements) || replacements.starts_with(&cache))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::PathBuf, sync::atomic::{AtomicUsize, Ordering}};

    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let path = std::env::temp_dir().join(format!(
                "vodka-path-test-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            // The test creates these exact directories; no recursive removal.
            let _ = fs::remove_dir(self.0.join("pack"));
            let _ = fs::remove_dir(&self.0);
        }
    }

    #[test]
    fn existing_and_nonexistent_overlaps() {
        let fixture = Fixture::new();
        let pack = fixture.0.join("pack");
        fs::create_dir(&pack).unwrap();
        assert!(overlap(&pack, &pack).unwrap());
        assert!(overlap(&pack.join("."), &pack).unwrap());
        assert!(overlap(&pack.join("new-cache"), &pack).unwrap());
        assert!(overlap(&fixture.0, &pack).unwrap());
        assert!(!pack.join("new-cache").exists());
    }

    #[test]
    fn independent_cache_and_similar_prefix_are_permitted() {
        let fixture = Fixture::new();
        let pack = fixture.0.join("pack");
        fs::create_dir(&pack).unwrap();
        let cache = fixture.0.join("cache");
        assert!(!overlap(&cache, &pack).unwrap());
        assert!(!overlap(&fixture.0.join("pack-other"), &pack).unwrap());
        assert!(!cache.exists());
    }
}
