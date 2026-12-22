//! The media types of the static web contract.
//!
//! Two tables live here, and they answer different questions:
//!
//! - [`media_type_for`] is the producer's table: which files of a built site
//!   a `ckd.static-web-manifest/v1` serves, and under which media type. A
//!   manifest records the media type of every file, and the validators only
//!   check that each one is in [`STATIC_WEB_MEDIA_TYPES_V1`], so this table can
//!   grow without changing any existing artifact.
//! - [`portable_tree_media_type_for`] is frozen. `ckd.portable-tree/1` and `/2`
//!   record a media type per entry and every validator recomputes it from the
//!   path, so the bytes of every existing tree depend on this exact table. A
//!   new extension here would make existing `/2` trees, which carry such files
//!   as `application/octet-stream`, fail validation.
//!
//! `tests/fixtures/static-web-files-v1/files.json` pins both tables, the
//! accepted set and the manifest's file limits. ato-api and the ato-contents
//! edge carry byte-identical copies and pin their accepted sets and limits to
//! it.

use std::path::Path;

/// Every media type a v1 manifest may record for a file, sorted.
///
/// ato-api (`services/static_web/contract.ts`) and the ato-contents edge
/// (`src/manifest.ts`) accept exactly this set. A type that one of them
/// refuses makes the whole manifest unservable while formation and publish
/// succeed.
///
/// Nothing executable is here: no `application/x-msdownload`, no shell or
/// server scripts, no `application/xhtml+xml`, and no `text/html` without its
/// charset.
pub const STATIC_WEB_MEDIA_TYPES_V1: &[&str] = &[
    "application/javascript; charset=utf-8",
    "application/json; charset=utf-8",
    "application/manifest+json; charset=utf-8",
    "application/octet-stream",
    "application/vnd.ms-fontobject",
    "application/wasm",
    "application/xml",
    "audio/aac",
    "audio/flac",
    "audio/mp4",
    "audio/mpeg",
    "audio/ogg",
    "audio/wav",
    "font/otf",
    "font/ttf",
    "font/woff",
    "font/woff2",
    "image/avif",
    "image/gif",
    "image/jpeg",
    "image/png",
    "image/svg+xml",
    "image/webp",
    "image/x-icon",
    "model/gltf+json",
    "model/gltf-binary",
    "text/css; charset=utf-8",
    "text/csv; charset=utf-8",
    "text/html; charset=utf-8",
    "text/javascript; charset=utf-8",
    "text/markdown; charset=utf-8",
    "text/plain; charset=utf-8",
    "video/mp4",
    "video/ogg",
    "video/webm",
];

pub fn is_allowed_media_type(media_type: &str) -> bool {
    STATIC_WEB_MEDIA_TYPES_V1.contains(&media_type)
}

const TEXT_PLAIN: &str = "text/plain; charset=utf-8";

/// License files that usually have no extension. Compared with the whole
/// file name, ASCII case-insensitively.
const LICENSE_FILE_NAMES: &[&str] = &["COPYING", "LICENCE", "LICENSE", "NOTICE"];

/// The media type a static site serves `path` under, or `None` when the file
/// is not part of a static site (a build script, a server script, an
/// executable, a repository dotfile).
///
/// An explicit, deterministic list: no OS MIME database and no content
/// sniffing. The extension is compared ASCII case-insensitively, so
/// `KICK.WAV` is served like `kick.wav`. A file with no extension is typed
/// only when it is one of the license files.
pub fn media_type_for(path: &str) -> Option<&'static str> {
    let path = Path::new(path);
    let Some(extension) = path.extension() else {
        let name = path.file_name()?.to_str()?;
        return LICENSE_FILE_NAMES
            .iter()
            .any(|license| license.eq_ignore_ascii_case(name))
            .then_some(TEXT_PLAIN);
    };
    let extension = extension.to_str()?.to_ascii_lowercase();
    Some(match extension.as_str() {
        // Scripts, data and documents.
        "js" | "mjs" => "application/javascript; charset=utf-8",
        "json" | "map" => "application/json; charset=utf-8",
        "webmanifest" => "application/manifest+json; charset=utf-8",
        "wasm" => "application/wasm",
        "bin" => "application/octet-stream",
        "xml" => "application/xml",
        "css" => "text/css; charset=utf-8",
        "csv" => "text/csv; charset=utf-8",
        "html" | "htm" => "text/html; charset=utf-8",
        "md" => "text/markdown; charset=utf-8",
        "txt" | "rle" => TEXT_PLAIN,
        // Images.
        "avif" => "image/avif",
        "gif" => "image/gif",
        "ico" => "image/x-icon",
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "svg" => "image/svg+xml",
        "webp" => "image/webp",
        // Fonts.
        "eot" => "application/vnd.ms-fontobject",
        "otf" => "font/otf",
        "ttf" => "font/ttf",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        // Audio.
        "aac" => "audio/aac",
        "flac" => "audio/flac",
        "m4a" => "audio/mp4",
        "mp3" => "audio/mpeg",
        "oga" | "ogg" | "opus" => "audio/ogg",
        "wav" => "audio/wav",
        // Video.
        "mp4" => "video/mp4",
        "ogv" => "video/ogg",
        "webm" => "video/webm",
        // 3D models.
        "glb" => "model/gltf-binary",
        "gltf" => "model/gltf+json",
        _ => return None,
    })
}

/// The frozen table of `ckd.portable-tree/1` and `/2`.
///
/// This is the static web table as it stood when those tree schemas were
/// defined, compared case-sensitively. Do not add to it: see the module
/// documentation. Every value is one [`media_type_for`] gives for the same
/// path, so a tree entry is always servable under the type it records.
pub fn portable_tree_media_type_for(path: &str) -> Option<&'static str> {
    let extension = Path::new(path).extension()?.to_str()?;
    match extension {
        "ico" => Some("image/x-icon"),
        "woff" => Some("font/woff"),
        "eot" => Some("application/vnd.ms-fontobject"),
        "js" | "mjs" => Some("application/javascript; charset=utf-8"),
        "json" => Some("application/json; charset=utf-8"),
        "wasm" => Some("application/wasm"),
        "bin" => Some("application/octet-stream"),
        "woff2" => Some("font/woff2"),
        "avif" => Some("image/avif"),
        "gif" => Some("image/gif"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "png" => Some("image/png"),
        "svg" => Some("image/svg+xml"),
        "webp" => Some("image/webp"),
        "css" => Some("text/css; charset=utf-8"),
        "html" | "htm" => Some("text/html; charset=utf-8"),
        "txt" => Some("text/plain; charset=utf-8"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Corpus {
        limits: Limits,
        accepted: Vec<String>,
        by_extension: BTreeMap<String, String>,
        by_file_name: BTreeMap<String, String>,
        portable_tree_by_extension: BTreeMap<String, String>,
        path_examples: BTreeMap<String, Option<String>>,
        refused_media_types: Vec<String>,
    }

    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Limits {
        max_file_count: usize,
        max_file_size: u64,
        max_total_size: u64,
    }

    fn corpus() -> Corpus {
        serde_json::from_str(include_str!(
            "../tests/fixtures/static-web-files-v1/files.json"
        ))
        .unwrap()
    }

    /// The same limits bind the producer and every validator: 32 MiB assets
    /// such as `ffmpeg-core.wasm` fit under the per-file limit.
    #[test]
    fn file_limits_match_the_shared_corpus() {
        let limits = corpus().limits;
        assert_eq!(crate::bundle::MAX_FILE_COUNT, limits.max_file_count);
        assert_eq!(crate::bundle::MAX_FILE_SIZE, limits.max_file_size);
        assert_eq!(crate::bundle::MAX_TOTAL_SIZE, limits.max_total_size);
    }

    #[test]
    fn accepted_media_types_match_the_shared_corpus() {
        let corpus = corpus();
        assert_eq!(STATIC_WEB_MEDIA_TYPES_V1, corpus.accepted);
        for media_type in &corpus.accepted {
            assert!(is_allowed_media_type(media_type), "{media_type}");
        }
        for media_type in &corpus.refused_media_types {
            assert!(!is_allowed_media_type(media_type), "{media_type}");
        }
    }

    /// Every extension the corpus lists, and no other. Probing a wide set of
    /// candidate extensions catches one that the code types and the corpus
    /// does not name.
    #[test]
    fn producer_table_matches_the_shared_corpus() {
        let corpus = corpus();
        for (extension, media_type) in &corpus.by_extension {
            assert_eq!(
                media_type_for(&format!("a.{extension}")),
                Some(media_type.as_str()),
                "{extension}"
            );
            assert_eq!(
                media_type_for(&format!("dir/A.{}", extension.to_ascii_uppercase())),
                Some(media_type.as_str()),
                "{extension} in upper case"
            );
        }
        for (name, media_type) in &corpus.by_file_name {
            assert_eq!(media_type_for(name), Some(media_type.as_str()), "{name}");
            assert_eq!(
                media_type_for(&format!("vendor/{}", name.to_ascii_lowercase())),
                Some(media_type.as_str()),
                "{name} in lower case"
            );
        }
        for (path, expected) in &corpus.path_examples {
            assert_eq!(media_type_for(path), expected.as_deref(), "{path}");
        }
        for candidate in PROBE_EXTENSIONS {
            assert_eq!(
                media_type_for(&format!("a.{candidate}")).map(str::to_owned),
                corpus.by_extension.get(*candidate).cloned(),
                "{candidate}"
            );
        }
        for media_type in corpus
            .by_extension
            .values()
            .chain(corpus.by_file_name.values())
        {
            assert!(is_allowed_media_type(media_type), "{media_type}");
        }
    }

    #[test]
    fn portable_tree_table_is_frozen_and_servable() {
        let corpus = corpus();
        for (extension, media_type) in &corpus.portable_tree_by_extension {
            assert_eq!(
                portable_tree_media_type_for(&format!("a.{extension}")),
                Some(media_type.as_str()),
                "{extension}"
            );
            // The static web table only grows: it types the same file the
            // same way, so a tree entry can be served as recorded.
            assert_eq!(
                corpus.by_extension.get(extension),
                Some(media_type),
                "{extension}"
            );
        }
        for candidate in PROBE_EXTENSIONS {
            assert_eq!(
                portable_tree_media_type_for(&format!("a.{candidate}")).map(str::to_owned),
                corpus.portable_tree_by_extension.get(*candidate).cloned(),
                "{candidate}"
            );
        }
        // Case-sensitive, and no file-name rules.
        assert_eq!(portable_tree_media_type_for("a.PNG"), None);
        assert_eq!(portable_tree_media_type_for("LICENSE"), None);
    }

    /// Extensions to probe: every key of both corpus tables plus common
    /// neighbours that must stay untyped.
    const PROBE_EXTENSIONS: &[&str] = &[
        "aac",
        "apk",
        "asp",
        "aspx",
        "avif",
        "bat",
        "bin",
        "bmp",
        "c",
        "cgi",
        "class",
        "cmd",
        "com",
        "css",
        "csv",
        "dll",
        "dmg",
        "doc",
        "eot",
        "exe",
        "flac",
        "gif",
        "glb",
        "gltf",
        "gz",
        "htaccess",
        "htm",
        "html",
        "ico",
        "jar",
        "jpeg",
        "jpg",
        "js",
        "json",
        "jsp",
        "jsx",
        "m4a",
        "m4v",
        "map",
        "md",
        "mid",
        "midi",
        "mjs",
        "mov",
        "mp3",
        "mp4",
        "msi",
        "oga",
        "ogg",
        "ogv",
        "opus",
        "otf",
        "pdf",
        "php",
        "pl",
        "png",
        "ps1",
        "py",
        "rb",
        "rle",
        "rs",
        "scss",
        "sh",
        "shtml",
        "so",
        "svg",
        "svgz",
        "tar",
        "tif",
        "toml",
        "ts",
        "tsx",
        "ttf",
        "txt",
        "vbs",
        "wasm",
        "wav",
        "weba",
        "webm",
        "webmanifest",
        "webp",
        "woff",
        "woff2",
        "xhtml",
        "xml",
        "xsl",
        "yaml",
        "yml",
        "zip",
    ];
}
