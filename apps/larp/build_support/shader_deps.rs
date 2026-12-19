//! Track quoted DXC includes per replacement shader. When the scanner cannot
//! prove the dependency set, ask DXC to rebuild rather than trusting old DXIL.
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub(crate) fn latest(source: &Path) -> Option<SystemTime> {
    fn scan(source: &Path, seen: &mut HashSet<PathBuf>) -> Option<SystemTime> {
        let source = source.canonicalize().ok()?;
        if seen.len() >= 256 || !seen.insert(source.clone()) {
            // A recursive include may be guarded, but don't guess at the
            // preprocessor's include context. DXC can resolve it.
            return None;
        }
        let mut latest = source.metadata().ok()?.modified().ok()?;
        let read = std::fs::read_to_string(&source).ok()?;
        // Token concatenation across lines can hide an include directive.
        if read.lines().any(|l| l.trim_end().ends_with('\\')) {
            return None;
        }
        let parent = source.parent()?;
        for line in read.lines() {
            let Some(directive) = line.trim_start_matches('\u{feff}').trim_start().strip_prefix('#') else { continue };
            let directive = directive.trim_start();
            // Comment-separated directives and macro includes are deliberately
            // unsupported in this fast path.
            if directive.starts_with('/') {
                return None;
            }
            let Some(arg) = directive.strip_prefix("include") else { continue };
            let (name, _) = arg.trim_start().strip_prefix('"')?.split_once('"')?;
            latest = latest.max(scan(&parent.join(name), seen)?);
        }
        seen.remove(&source);
        Some(latest)
    }
    scan(source, &mut HashSet::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nexus_shader_include_tracking_is_transitive_and_local() {
        let root = std::env::temp_dir().join(format!("nexus-includes-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let write = |name: &str, body: &str| {
            let path = root.join(name);
            std::fs::write(&path, body).unwrap();
            path
        };
        let main = write("main.hlsl", "# include \"a.hlsli\"\n");
        let a = write("a.hlsli", "#include \"b.hlsli\"\n");
        let b = write("b.hlsli", "#define X 1\n");
        let unrelated = write("unused.hlsli", "#define Y 1\n");
        let time = |path: &Path| path.metadata().unwrap().modified().unwrap();
        let expected = [time(&main), time(&a), time(&b)].into_iter().max().unwrap();
        let future = expected + std::time::Duration::from_secs(60);
        std::fs::OpenOptions::new().write(true).open(unrelated).unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(future)).unwrap();
        assert_eq!(latest(&main), Some(expected));
        write("b.hlsli", "#include \"a.hlsli\"\n");
        assert_eq!(latest(&main), None, "cycle");
        std::fs::remove_file(b).unwrap();
        assert_eq!(latest(&main), None, "missing file");
        write("main.hlsl", "#include MACRO_INCLUDE\n");
        assert_eq!(latest(&main), None, "unsupported preprocessor expression");
        std::fs::remove_dir_all(root).unwrap();
    }
}
