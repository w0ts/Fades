//! Guards for touching the disk below a root: no link is ever followed.

use std::io::{Error, ErrorKind, Result};
use std::path::Path;

/// Fails when any component of `rel` that exists below `root` is a link (or
/// is not a directory where a directory is needed). Components that do not
/// exist yet are fine. The last component may be a file.
pub fn refuse_links(root: &Path, rel: &Path) -> Result<()> {
    let mut path = root.to_path_buf();
    for part in rel.components() {
        path.push(part);
        match std::fs::symlink_metadata(&path) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(Error::new(ErrorKind::InvalidInput, "a link in the path"));
            }
            Ok(_) => {}
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_and_missing_paths_pass() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("a/b")).unwrap();
        assert!(refuse_links(dir.path(), Path::new("a/b/c.txt")).is_ok());
        assert!(refuse_links(dir.path(), Path::new("x/y/z")).is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_anywhere_in_the_path_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(outside.path(), dir.path().join("l")).unwrap();
        assert!(refuse_links(dir.path(), Path::new("l/file")).is_err());
        assert!(refuse_links(dir.path(), Path::new("l")).is_err());
        std::fs::write(outside.path().join("t"), "").unwrap();
        std::os::unix::fs::symlink(outside.path().join("t"), dir.path().join("f")).unwrap();
        assert!(refuse_links(dir.path(), Path::new("f")).is_err());
    }
}
