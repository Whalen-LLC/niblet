use std::fs;
use std::path::{Component, Path, PathBuf};

use crate::error::{Error, Result};

pub const MAX_SLUG_LEN: usize = 64;
pub const MAX_IDENTIFIER_LEN: usize = 64;

pub fn validate_slug(slug: &str) -> Result<()> {
    let bytes = slug.as_bytes();
    if bytes.is_empty() || bytes.len() > MAX_SLUG_LEN {
        return Err(Error::InvalidSlug(slug.to_string()));
    }
    if bytes[0] == b'-' || bytes[bytes.len() - 1] == b'-' {
        return Err(Error::InvalidSlug(slug.to_string()));
    }

    let mut prev_hyphen = false;
    for &b in bytes {
        let valid = b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-';
        if !valid || (b == b'-' && prev_hyphen) {
            return Err(Error::InvalidSlug(slug.to_string()));
        }
        prev_hyphen = b == b'-';
    }
    Ok(())
}

pub fn is_protected_table_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.starts_with("_niblet_") || lower.starts_with("sqlite_")
}

pub fn validate_identifier(ident: &str) -> Result<()> {
    let bytes = ident.as_bytes();
    if bytes.is_empty() || bytes.len() > MAX_IDENTIFIER_LEN {
        return Err(Error::InvalidIdentifier(ident.to_string()));
    }
    if !bytes[0].is_ascii_lowercase() {
        return Err(Error::InvalidIdentifier(ident.to_string()));
    }
    if !bytes
        .iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_')
    {
        return Err(Error::InvalidIdentifier(ident.to_string()));
    }
    Ok(())
}

pub fn validate_user_table_name(name: &str) -> Result<()> {
    if is_protected_table_name(name) {
        return Err(Error::ProtectedTable(name.to_string()));
    }
    validate_identifier(name)
}

pub fn validate_markdown_rel_path(rel_path: &str) -> Result<PathBuf> {
    if rel_path.is_empty() {
        return Err(Error::InvalidPath(
            rel_path.to_string(),
            "path must not be empty".to_string(),
        ));
    }
    if rel_path.contains('\0') || rel_path.contains('\\') {
        return Err(Error::InvalidPath(
            rel_path.to_string(),
            "path contains forbidden characters".to_string(),
        ));
    }

    let path = Path::new(rel_path);
    if path.is_absolute() {
        return Err(Error::InvalidPath(
            rel_path.to_string(),
            "path must be relative".to_string(),
        ));
    }

    let mut clean = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(seg) => {
                let s = seg.to_str().ok_or_else(|| {
                    Error::InvalidPath(rel_path.to_string(), "path must be valid UTF-8".to_string())
                })?;
                if s.is_empty() || s == "." || s == ".." {
                    return Err(Error::InvalidPath(
                        rel_path.to_string(),
                        "invalid path segment".to_string(),
                    ));
                }
                clean.push(s);
            }
            _ => {
                return Err(Error::InvalidPath(
                    rel_path.to_string(),
                    "path traversal or non-relative component is not allowed".to_string(),
                ));
            }
        }
    }

    let ext = clean.extension().and_then(|e| e.to_str());
    if !matches!(ext, Some("md" | "mdx")) {
        return Err(Error::InvalidPath(
            rel_path.to_string(),
            "only .md and .mdx files are allowed".to_string(),
        ));
    }

    let file_name = clean
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    let stem_len = file_name.len().saturating_sub(ext.unwrap().len() + 1);
    if stem_len == 0 {
        return Err(Error::InvalidPath(
            rel_path.to_string(),
            "file name stem must not be empty".to_string(),
        ));
    }

    Ok(clean)
}

pub fn resolve_read_path(doc_dir: &Path, rel_path: &str) -> Result<PathBuf> {
    let rel = validate_markdown_rel_path(rel_path)?;
    let root = fs::canonicalize(doc_dir)?;
    ensure_no_escaping_symlink(&root, &rel, rel_path)?;

    let candidate = root.join(&rel);
    let canon = match fs::canonicalize(&candidate) {
        Ok(p) => p,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(Error::FileNotFound(rel_path.to_string()));
        }
        Err(e) => return Err(Error::Io(e)),
    };

    if !canon.starts_with(&root) {
        return Err(Error::InvalidPath(
            rel_path.to_string(),
            "path escapes smart doc directory".to_string(),
        ));
    }
    if !canon.is_file() {
        return Err(Error::InvalidPath(
            rel_path.to_string(),
            "path is not a regular file".to_string(),
        ));
    }
    Ok(canon)
}

pub fn resolve_write_path(doc_dir: &Path, rel_path: &str) -> Result<PathBuf> {
    let rel = validate_markdown_rel_path(rel_path)?;
    let root = fs::canonicalize(doc_dir)?;
    ensure_no_escaping_symlink(&root, &rel, rel_path)?;

    let candidate = root.join(&rel);
    if let Ok(meta) = fs::symlink_metadata(&candidate)
        && meta.is_dir()
    {
        return Err(Error::InvalidPath(
            rel_path.to_string(),
            "path points to a directory".to_string(),
        ));
    }
    Ok(candidate)
}

fn ensure_no_escaping_symlink(root: &Path, rel: &Path, raw_rel: &str) -> Result<()> {
    let mut cur = root.to_path_buf();
    for component in rel.components() {
        cur.push(component);
        match fs::symlink_metadata(&cur) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    let canon = fs::canonicalize(&cur).map_err(|_| {
                        Error::InvalidPath(
                            raw_rel.to_string(),
                            "dangling or escaping symlink is not allowed".to_string(),
                        )
                    })?;
                    if !canon.starts_with(root) {
                        return Err(Error::InvalidPath(
                            raw_rel.to_string(),
                            "symlink escapes smart doc directory".to_string(),
                        ));
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
            Err(e) => return Err(Error::Io(e)),
        }
    }
    Ok(())
}
