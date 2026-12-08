//! Structured CommonMark release blocks and semantic version ordering.

use std::cmp::Ordering;

use serde::{Deserialize, Serialize};

use crate::versions::parse_plain_semver;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseSpan {
    pub text: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub strong: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub emphasis: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub code: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub href: Option<String>,
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum ReleaseBlock {
    Heading {
        level: u8,
        spans: Vec<ReleaseSpan>,
    },
    Paragraph {
        spans: Vec<ReleaseSpan>,
    },
    List {
        ordered: bool,
        items: Vec<Vec<ReleaseSpan>>,
    },
    Image {
        src: String,
        alt: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        width: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        height: Option<u32>,
    },
    Video {
        src: String,
        fallback: String,
        alt: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        width: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        height: Option<u32>,
    },
    Film {
        stream: String,
        poster: String,
        alt: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        width: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        height: Option<u32>,
    },
}

impl ReleaseBlock {
    pub fn is_media(&self) -> bool {
        matches!(
            self,
            Self::Image { .. } | Self::Video { .. } | Self::Film { .. }
        )
    }

    pub fn media_alt(&self) -> Option<&str> {
        match self {
            Self::Image { alt, .. } | Self::Video { alt, .. } | Self::Film { alt, .. } => {
                Some(alt.as_str())
            }
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppRelease {
    pub version: String,
    pub date: String,
    pub title: String,
    pub blocks: Vec<ReleaseBlock>,
}

pub fn release_area_of(item: &[ReleaseSpan]) -> Option<&str> {
    let first = item.first()?;
    if first.strong && item.len() > 1 {
        Some(first.text.trim())
    } else {
        None
    }
}

/// Compares semantic versions; a version that does not parse as `major.minor.patch` sorts first.
pub fn compare_versions(left: &str, right: &str) -> Ordering {
    let parsed_left = parse_plain_semver(left).ok();
    let parsed_right = parse_plain_semver(right).ok();
    match (parsed_left, parsed_right) {
        (Some(a), Some(b)) => a.cmp(&b),
        (None, Some(_)) => Ordering::Less,
        (Some(_), None) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

pub fn newest_first(versions: &[String]) -> Vec<String> {
    let mut out = versions.to_vec();
    out.sort_by(|left, right| compare_versions(right, left));
    out
}
