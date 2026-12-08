//! TypeScript What's New module generation for web applications.

use indexmap::IndexMap;

use crate::blocks::ReleaseBlock;
use crate::config::{Config, directory_of};
use crate::media_size::MediaSize;
use crate::release::{
    RELEASE_FILE_NAME, Release, TranslatedRelease, release_dir_of, translation_file_name_of,
};

fn release_module_name_of(version: &str, language: Option<&str>) -> String {
    match language {
        None => format!("{version}.generated"),
        Some(tag) => format!("{version}.{tag}.generated"),
    }
}

pub fn release_module_path_of(directory: &str, version: &str, language: Option<&str>) -> String {
    format!(
        "{}{}.ts",
        directory_of(directory),
        release_module_name_of(version, language)
    )
}

pub fn build_holds_release(files: &[String], version: &str, language: Option<&str>) -> bool {
    let prefix = format!("{}-", release_module_name_of(version, language));
    files
        .iter()
        .any(|file| file.starts_with(&prefix) && file.ends_with(".js"))
}

fn relative_posix(from_dir: &str, to_path: &str) -> String {
    let from_parts: Vec<&str> = from_dir
        .trim_end_matches('/')
        .split('/')
        .filter(|s| !s.is_empty() && *s != ".")
        .collect();
    let to_parts: Vec<&str> = to_path
        .split('/')
        .filter(|s| !s.is_empty() && *s != ".")
        .collect();

    let mut common = 0;
    while common < from_parts.len()
        && common < to_parts.len()
        && from_parts[common] == to_parts[common]
    {
        common += 1;
    }

    let mut segments = vec![".."; from_parts.len() - common];
    for part in &to_parts[common..] {
        segments.push(*part);
    }
    let joined = segments.join("/");
    if joined.starts_with('.') {
        joined
    } else {
        format!("./{joined}")
    }
}

fn json_str(value: &str) -> String {
    serde_json::to_string(value).expect("string serializes to JSON")
}

pub fn release_module_of(
    config: &Config,
    directory: &str,
    release: &Release,
    language: Option<&str>,
    size_of: impl Fn(&str) -> Option<MediaSize>,
) -> String {
    let rel_dir = release_dir_of(config, release.package.as_deref(), &release.version);
    let media_url = |file: &str| -> String {
        let target = format!("{rel_dir}{file}");
        let rel = relative_posix(&directory_of(directory), &target);
        format!("new URL({}, import.meta.url).href", json_str(&rel))
    };
    let size_suffix = |file: &str| -> String {
        match size_of(file) {
            None => String::new(),
            Some(sz) => format!(", width: {}, height: {}", sz.width, sz.height),
        }
    };

    let mut lines = Vec::new();
    let doc_name = match language {
        None => RELEASE_FILE_NAME.to_owned(),
        Some(tag) => translation_file_name_of(tag),
    };
    lines.push("/**".to_owned());
    lines.push(format!(
        " * Release {}, from {rel_dir}{doc_name}, as `kazix app-modules write`",
        release.version
    ));
    lines.push(
        " * copies it. `kazix app-modules check` fails when this file and the release disagree."
            .to_owned(),
    );
    lines.push(" */".to_owned());
    lines.push(String::new());
    lines.push("export const release = {".to_owned());
    lines.push(format!("  version: {},", json_str(&release.version)));
    lines.push(format!("  date: {},", json_str(&release.date)));
    lines.push(format!("  title: {},", json_str(&release.title)));
    lines.push("  blocks: [".to_owned());

    for block in &release.blocks {
        let rendered = match block {
            ReleaseBlock::Image { src, alt, .. } => {
                format!(
                    "{{ kind: \"image\", src: {}, alt: {}{} }}",
                    media_url(src),
                    json_str(alt),
                    size_suffix(src)
                )
            }
            ReleaseBlock::Video {
                src, fallback, alt, ..
            } => {
                format!(
                    "{{ kind: \"video\", src: {}, fallback: {}, alt: {}{} }}",
                    media_url(src),
                    media_url(fallback),
                    json_str(alt),
                    size_suffix(fallback)
                )
            }
            ReleaseBlock::Film {
                stream,
                poster,
                alt,
                ..
            } => {
                format!(
                    "{{ kind: \"film\", stream: {}, poster: {}, alt: {}{} }}",
                    json_str(stream),
                    media_url(poster),
                    json_str(alt),
                    size_suffix(poster)
                )
            }
            ReleaseBlock::Heading { .. }
            | ReleaseBlock::Paragraph { .. }
            | ReleaseBlock::List { .. } => {
                serde_json::to_string(block).expect("block serializes to JSON")
            }
        };
        lines.push(format!("    {rendered},"));
    }

    lines.push("  ],".to_owned());
    lines.push("} as const;".to_owned());
    lines.push(String::new());
    lines.join("\n")
}

pub fn release_modules_of(
    config: &Config,
    directory: &str,
    releases: &[TranslatedRelease],
    size_of: impl Fn(Option<&str>, &str, &str) -> Option<MediaSize>,
) -> IndexMap<String, String> {
    let mut modules = IndexMap::new();
    for translated in releases {
        let pkg = translated.source.package.as_deref();
        let src_path = release_module_path_of(directory, &translated.source.version, None);
        let src_content = release_module_of(config, directory, &translated.source, None, |file| {
            size_of(pkg, &translated.source.version, file)
        });
        modules.insert(src_path, src_content);

        for (lang, rel) in &translated.translations {
            let lang_path = release_module_path_of(directory, &rel.version, Some(lang));
            let lang_content = release_module_of(config, directory, rel, Some(lang), |file| {
                size_of(pkg, &rel.version, file)
            });
            modules.insert(lang_path, lang_content);
        }
    }
    modules
}
