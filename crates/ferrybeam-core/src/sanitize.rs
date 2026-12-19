//! Turning file names and relative paths announced by a peer into something
//! that is safe to create inside the received-files root.
//!
//! Names from the network are untrusted: they may contain path separators,
//! `..`, control characters, characters that are illegal on Windows, or
//! Windows device names such as `CON`. The functions here never return a
//! component that can escape the directory it is joined to.

use std::path::{Path, PathBuf};

/// Longest file name component we create, in bytes.
pub const MAX_COMPONENT_BYTES: usize = 200;
/// Deepest folder nesting we recreate from a `rel_path`.
pub const MAX_DEPTH: usize = 32;
/// Name used when nothing usable remains after sanitizing.
pub const FALLBACK_NAME: &str = "file";

const RESERVED: &[&str] = &[
    "CON",
    "PRN",
    "AUX",
    "NUL",
    "COM1",
    "COM2",
    "COM3",
    "COM4",
    "COM5",
    "COM6",
    "COM7",
    "COM8",
    "COM9",
    "COM0",
    "LPT1",
    "LPT2",
    "LPT3",
    "LPT4",
    "LPT5",
    "LPT6",
    "LPT7",
    "LPT8",
    "LPT9",
    "LPT0",
    "CONIN$",
    "CONOUT$",
    // Windows also treats the superscript digits one to three as digits here
    // ("COM¹" is a serial port).
    "COM\u{00B9}",
    "COM\u{00B2}",
    "COM\u{00B3}",
    "LPT\u{00B9}",
    "LPT\u{00B2}",
    "LPT\u{00B3}",
];

fn is_illegal(c: char) -> bool {
    c.is_control()
        || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
        // Unicode characters that render as or normalize to separators / dots
        // or that reorder the displayed name.
        || matches!(
            c,
            '\u{2044}' | '\u{2215}' | '\u{29F8}' | '\u{FF0F}' | '\u{FF3C}' | '\u{202A}'
                ..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{200E}' | '\u{200F}' | '\u{FEFF}'
        )
}

fn truncate_bytes(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// Sanitizes one path component (a file or directory name).
///
/// The result is never empty, never `.` or `..`, contains no separator, no
/// control character, no character Windows forbids, does not end in a dot or
/// space, is not a Windows device name and is at most
/// [`MAX_COMPONENT_BYTES`] long (the extension is kept when shortening).
pub fn sanitize_component(raw: &str) -> String {
    let mut s: String = raw
        .chars()
        .map(|c| if is_illegal(c) { '_' } else { c })
        .collect();
    // Windows silently strips trailing dots and spaces, which would make two
    // different names collide or turn "name. " into "name".
    let trimmed = s.trim_matches(|c: char| c == ' ' || c == '\u{00A0}');
    let trimmed = trimmed.trim_end_matches(['.', ' ']);
    s = trimmed.to_string();
    // "." and ".." (and any other all-dot name) are empty at this point.
    if s.is_empty() {
        return FALLBACK_NAME.to_string();
    }
    if s.len() > MAX_COMPONENT_BYTES {
        // Keep a short extension if there is one.
        let (stem, ext) = match s.rfind('.') {
            Some(i) if i > 0 && s.len() - i <= 16 => (&s[..i], &s[i..]),
            _ => (s.as_str(), ""),
        };
        let stem = truncate_bytes(stem, MAX_COMPONENT_BYTES - ext.len());
        let stem = stem.trim_end_matches(['.', ' ']);
        s = format!("{stem}{ext}");
        if s.is_empty() {
            return FALLBACK_NAME.to_string();
        }
    }
    // Device names are reserved with any extension ("NUL.txt") and in any case.
    let stem = s.split('.').next().unwrap_or("").trim_end_matches(' ');
    if RESERVED.iter().any(|r| r.eq_ignore_ascii_case(stem)) {
        s.insert(0, '_');
    }
    s
}

/// Sanitizes a file name announced by a peer. Any directory part is dropped.
pub fn sanitize_file_name(raw: &str) -> String {
    let last = raw
        .rsplit(['/', '\\'])
        .find(|part| !part.is_empty())
        .unwrap_or("");
    sanitize_component(last)
}

/// Splits an announced relative path (`dir/sub/name`) into sanitized
/// directory components. The last component (the file name) is dropped: the
/// caller uses the sanitized `name` of the item for it.
///
/// `.` and empty components are skipped, `..` components are dropped (never
/// interpreted), and at most [`MAX_DEPTH`] directories are returned.
pub fn sanitize_rel_dirs(rel_path: &str) -> Vec<String> {
    let mut parts: Vec<&str> = rel_path
        .split(['/', '\\'])
        .filter(|p| !p.is_empty() && *p != "." && *p != "..")
        .collect();
    // Last component is the file name.
    parts.pop();
    parts
        .into_iter()
        .take(MAX_DEPTH)
        .map(sanitize_component)
        .collect()
}

/// Builds the directory a file item is saved into: `received_root` plus the
/// sanitized folders of `rel_path`. The result is always inside
/// `received_root`.
pub fn target_dir(received_root: &Path, rel_path: Option<&str>) -> PathBuf {
    let mut dir = received_root.to_path_buf();
    if let Some(rel) = rel_path {
        for part in sanitize_rel_dirs(rel) {
            dir.push(part);
        }
    }
    dir
}

/// Returns `name`, `stem (1).ext`, `stem (2).ext`, ... for the given index.
pub fn numbered_name(name: &str, index: u32) -> String {
    if index == 0 {
        return name.to_string();
    }
    // A leading dot is part of the stem (".bashrc"), not an extension.
    match name.rfind('.') {
        Some(i) if i > 0 => format!("{} ({}){}", &name[..i], index, &name[i..]),
        _ => format!("{name} ({index})"),
    }
}

/// Lexical containment check used as a last line of defence before creating
/// a file: `path` must be `root` or below it, without any `..` component.
pub fn is_inside(root: &Path, path: &Path) -> bool {
    use std::path::Component;
    if path.components().any(|c| matches!(c, Component::ParentDir)) {
        return false;
    }
    path.starts_with(root)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_names_are_kept() {
        assert_eq!(sanitize_file_name("report.pdf"), "report.pdf");
        assert_eq!(sanitize_file_name("照片 2024.jpg"), "照片 2024.jpg");
        assert_eq!(sanitize_file_name(".bashrc"), ".bashrc");
        assert_eq!(sanitize_file_name("archive.tar.gz"), "archive.tar.gz");
    }

    #[test]
    fn path_separators_are_stripped() {
        assert_eq!(sanitize_file_name("../../etc/passwd"), "passwd");
        assert_eq!(
            sanitize_file_name("..\\..\\Windows\\System32\\evil.dll"),
            "evil.dll"
        );
        assert_eq!(sanitize_file_name("/abs/path/file.txt"), "file.txt");
        assert_eq!(sanitize_file_name("C:\\Users\\me\\x.txt"), "x.txt");
        assert_eq!(sanitize_file_name("dir/"), "dir");
        for name in [
            "a/b", "a\\b", "..", ".", "", "/", "\\", "../..", "....", ". . .",
        ] {
            let s = sanitize_file_name(name);
            assert!(!s.contains('/') && !s.contains('\\'), "{name:?} -> {s:?}");
            assert!(s != ".." && s != "." && !s.is_empty(), "{name:?} -> {s:?}");
        }
    }

    #[test]
    fn superscript_device_names_are_reserved() {
        for (name, want) in [
            ("COM\u{00B9}", "_COM\u{00B9}"),
            ("com\u{00B2}.txt", "_com\u{00B2}.txt"),
            ("Com\u{00B3}", "_Com\u{00B3}"),
            ("LPT\u{00B9}.log", "_LPT\u{00B9}.log"),
            ("lpt\u{00B2}", "_lpt\u{00B2}"),
            ("LPT\u{00B3} .tar.gz", "_LPT\u{00B3} .tar.gz"),
        ] {
            assert_eq!(sanitize_file_name(name), want, "{name:?}");
            assert_eq!(sanitize_component(name), want, "{name:?}");
        }
        // Other superscripts and longer names are ordinary names.
        assert_eq!(sanitize_file_name("COM\u{2074}"), "COM\u{2074}");
        assert_eq!(sanitize_file_name("COM\u{00B9}x"), "COM\u{00B9}x");
    }

    #[test]
    fn dot_names_fall_back() {
        assert_eq!(sanitize_file_name(".."), FALLBACK_NAME);
        assert_eq!(sanitize_file_name("."), FALLBACK_NAME);
        assert_eq!(sanitize_file_name(""), FALLBACK_NAME);
        assert_eq!(sanitize_file_name("   "), FALLBACK_NAME);
        assert_eq!(sanitize_file_name("..."), FALLBACK_NAME);
        assert_eq!(sanitize_file_name("foo/.."), FALLBACK_NAME);
    }

    #[test]
    fn illegal_characters_are_replaced() {
        assert_eq!(
            sanitize_file_name("a<b>c:d\"e|f?g*h.txt"),
            "a_b_c_d_e_f_g_h.txt"
        );
        assert_eq!(sanitize_file_name("new\nline\t.txt"), "new_line_.txt");
        assert_eq!(sanitize_file_name("nul\0byte"), "nul_byte");
        // Alternate data stream syntax must not survive.
        assert_eq!(sanitize_file_name("file.txt:hidden"), "file.txt_hidden");
        // Right-to-left override used to disguise extensions.
        assert_eq!(sanitize_file_name("gnp\u{202E}exe.scr"), "gnp_exe.scr");
        // Unicode slash look-alikes.
        assert!(!sanitize_file_name("a\u{2215}b\u{FF0F}c").contains('\u{2215}'));
    }

    #[test]
    fn trailing_dots_and_spaces_are_trimmed() {
        assert_eq!(sanitize_file_name("name. "), "name");
        assert_eq!(sanitize_file_name("name..."), "name");
        assert_eq!(sanitize_file_name("  padded.txt  "), "padded.txt");
    }

    #[test]
    fn reserved_names_are_prefixed() {
        assert_eq!(sanitize_file_name("CON"), "_CON");
        assert_eq!(sanitize_file_name("nul.txt"), "_nul.txt");
        assert_eq!(sanitize_file_name("Com1.tar.gz"), "_Com1.tar.gz");
        assert_eq!(sanitize_file_name("LPT9"), "_LPT9");
        assert_eq!(sanitize_file_name("aux "), "_aux");
        assert_eq!(sanitize_file_name("CONSOLE.txt"), "CONSOLE.txt");
        assert_eq!(sanitize_file_name("com10"), "com10");
    }

    #[test]
    fn long_names_are_shortened_keeping_extension() {
        let long = format!("{}.jpeg", "é".repeat(400));
        let s = sanitize_file_name(&long);
        assert!(s.len() <= MAX_COMPONENT_BYTES);
        assert!(s.ends_with(".jpeg"));
        assert!(s.is_char_boundary(s.len()));
        let no_ext = "x".repeat(5000);
        assert_eq!(sanitize_file_name(&no_ext).len(), MAX_COMPONENT_BYTES);
    }

    #[test]
    fn rel_dirs_never_escape() {
        assert_eq!(
            sanitize_rel_dirs("photos/2024/a.jpg"),
            vec!["photos", "2024"]
        );
        assert_eq!(sanitize_rel_dirs("a.jpg"), Vec::<String>::new());
        assert_eq!(sanitize_rel_dirs(""), Vec::<String>::new());
        assert_eq!(sanitize_rel_dirs("../../../etc/passwd"), vec!["etc"]);
        assert_eq!(sanitize_rel_dirs("a/../../b/c.txt"), vec!["a", "b"]);
        assert_eq!(sanitize_rel_dirs("/abs/dir/x"), vec!["abs", "dir"]);
        assert_eq!(sanitize_rel_dirs("C:\\Windows\\x"), vec!["C_", "Windows"]);
        assert_eq!(sanitize_rel_dirs("a//./b/x"), vec!["a", "b"]);
        assert_eq!(sanitize_rel_dirs("con/aux/x"), vec!["_con", "_aux"]);
        let deep = "d/".repeat(100) + "f";
        assert_eq!(sanitize_rel_dirs(&deep).len(), MAX_DEPTH);
    }

    #[test]
    fn target_dir_stays_inside_the_received_root() {
        let root = Path::new("/received");
        for rel in [
            "../../x",
            "..\\..\\x",
            "/etc/passwd",
            "a/../../../b/c",
            "C:\\Windows\\System32\\x",
            "\\\\server\\share\\x",
            "normal/sub/file",
        ] {
            let dir = target_dir(root, Some(rel));
            assert!(is_inside(root, &dir), "{rel:?} -> {dir:?}");
            let file = dir.join(sanitize_file_name(rel));
            assert!(is_inside(root, &file), "{rel:?} -> {file:?}");
        }
        assert_eq!(target_dir(root, None), root);
    }

    #[test]
    fn is_inside_rejects_parent_components() {
        let root = Path::new("/received");
        assert!(is_inside(root, Path::new("/received/a/b")));
        assert!(!is_inside(root, Path::new("/received/../etc")));
        assert!(!is_inside(root, Path::new("/other/a")));
    }

    #[test]
    fn numbered_names() {
        assert_eq!(numbered_name("a.txt", 0), "a.txt");
        assert_eq!(numbered_name("a.txt", 1), "a (1).txt");
        assert_eq!(numbered_name("a.tar.gz", 2), "a.tar (2).gz");
        assert_eq!(numbered_name("noext", 3), "noext (3)");
        assert_eq!(numbered_name(".bashrc", 1), ".bashrc (1)");
    }
}
