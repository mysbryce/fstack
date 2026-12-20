//! The pure parts of the self-update (`server/update/rules.ts`): versions, GitHub's release, which files to download and
//! when an update must be refused.

use icu_collator::options::CollatorOptions;
use icu_collator::preferences::CollationNumericOrdering;
use icu_collator::{Collator, CollatorBorrowed, CollatorPreferences};
use regex::Regex;
use serde_json::Value;
use std::sync::LazyLock;

pub const RELEASES_URL: &str = "https://api.github.com/repos/mysbryce/fstack/releases/latest";
/// Where GitHub keeps a release's files: the only place a download may come from (a test's own server aside).
pub const DOWNLOADS_URL: &str = "https://github.com/mysbryce/fstack/releases/download/";
const TAG_URL: &str = "https://github.com/mysbryce/fstack/releases/tag/";
const MAX_NOTES: usize = 50_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    /// "0.2.0": the tag without its "v".
    pub version: String,
    /// "v0.2.0".
    pub tag: String,
    pub notes: String,
    pub url: String,
    pub assets: Vec<Asset>,
}

/// A file attached to a release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asset {
    pub name: String,
    pub url: String,
}

static SEMVER: LazyLock<Regex> = LazyLock::new(|| {
    // [0-9], not \d: JavaScript's \d is ASCII and Rust's is Unicode.
    Regex::new(r"^v?([0-9]{1,9})\.([0-9]{1,9})\.([0-9]{1,9})(?:-([0-9A-Za-z][0-9A-Za-z.-]*))?(?:\+[0-9A-Za-z.-]+)?$")
        .expect("a valid pattern")
});

/// `Intl.Collator("en", { numeric: true })`, which the TypeScript compares pre-release parts with.
static PRE: LazyLock<CollatorBorrowed<'static>> = LazyLock::new(|| {
    let mut prefs = CollatorPreferences::default();
    prefs.numeric_ordering = Some(CollationNumericOrdering::True);
    Collator::try_new(prefs, CollatorOptions::default()).expect("the collation data is compiled in")
});

struct Version {
    core: [u64; 3],
    pre: String,
}

// shortcut: pre-release parts compare as one natural-order string, not identifier by identifier; fix if a release is ever tagged with one.
fn parse(v: &str) -> Option<Version> {
    let m = SEMVER.captures(v)?;
    let n = |i: usize| m[i].parse().ok();
    Some(Version {
        core: [n(1)?, n(2)?, n(3)?],
        pre: m.get(4).map_or("", |p| p.as_str()).to_owned(),
    })
}

/// True when `latest` is a higher version than `current`. Anything that is not semver is never newer.
pub fn is_newer(latest: &str, current: &str) -> bool {
    let (Some(a), Some(b)) = (parse(latest), parse(current)) else {
        return false;
    };
    if a.core != b.core {
        return a.core > b.core;
    }
    if a.pre == b.pre {
        return false;
    }
    // 1.0.0 comes after 1.0.0-rc.1.
    if a.pre.is_empty() || b.pre.is_empty() {
        return a.pre.is_empty();
    }
    PRE.compare(&a.pre, &b.pre).is_gt()
}

/// What GitHub's "latest release" answers, or None when it holds no usable tag.
pub fn parse_release(json: &Value) -> Option<Release> {
    let tag = json["tag_name"].as_str()?;
    parse(tag)?;
    let url = json["html_url"]
        .as_str()
        .filter(|u| u.starts_with("https://github.com/"))
        .map_or_else(|| format!("{TAG_URL}{tag}"), str::to_owned);
    let assets = json["assets"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|a| {
            Some(Asset {
                name: a["name"].as_str()?.to_owned(),
                url: a["browser_download_url"].as_str()?.to_owned(),
            })
        })
        .collect();
    Some(Release {
        version: tag.strip_prefix('v').unwrap_or(tag).to_owned(),
        tag: tag.to_owned(),
        // shortcut: counts chars, where the TypeScript counts UTF-16 units; the cut only has to be about this long.
        notes: json["body"].as_str().unwrap_or("").chars().take(MAX_NOTES).collect(),
        url,
        assets,
    })
}

/// The zip for this computer and the checksum published beside it, as `<zip>.sha256`.
pub fn pick_assets<'a>(release: &'a Release, zip: &str) -> Option<(&'a Asset, &'a Asset)> {
    let find = |name: &str| release.assets.iter().find(|a| a.name == name);
    Some((find(zip)?, find(&format!("{zip}.sha256"))?))
}

/// The hash in a `.sha256` file: `sha256sum`'s "<hash>  <name>", or the hash alone.
pub fn parse_checksum(text: &str) -> Option<String> {
    let hash = text.trim_start_matches('\u{feff}').split_whitespace().next()?;
    (hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit())).then(|| hash.to_ascii_lowercase())
}

pub struct State {
    /// The release has a zip for this computer and its checksum.
    pub asset: bool,
    /// A session in some workspace is running a turn.
    pub busy: bool,
}

/// The error key for the first reason not to update, or None when nothing stands in the way.
pub fn refusal(s: &State) -> Option<&'static str> {
    if !s.asset {
        Some("err.updateNoAsset")
    } else if s.busy {
        Some("err.updateBusy")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn compares_versions_the_way_semver_does_with_or_without_a_leading_v() {
        assert!(is_newer("v0.2.0", "0.1.0"));
        assert!(is_newer("0.1.1", "0.1.0"));
        assert!(is_newer("1.0.0", "0.9.9"));
        // Numbers, not text: 0.10.0 is after 0.9.0.
        assert!(is_newer("0.10.0", "0.9.0"));
        assert!(!is_newer("0.9.0", "0.10.0"));
        assert!(!is_newer("v0.1.0", "0.1.0"));
        assert!(!is_newer("0.1.0", "0.2.0"));
    }

    #[test]
    fn a_pre_release_is_before_its_release_and_what_is_not_semver_is_never_newer() {
        assert!(is_newer("1.0.0", "1.0.0-rc.1"));
        assert!(!is_newer("1.0.0-rc.1", "1.0.0"));
        assert!(is_newer("1.0.0-rc.2", "1.0.0-rc.1"));
        assert!(is_newer("1.0.0-rc.10", "1.0.0-rc.2"));
        assert!(!is_newer("nightly", "0.1.0"));
        assert!(!is_newer("0.2.0", "dev"));
        assert!(!is_newer("0.2", "0.1.0"));
        // JavaScript's \d is ASCII: an Arabic-Indic digit is no version.
        assert!(!is_newer("1.0.\u{661}", "0.1.0"));
    }

    #[test]
    fn reads_a_github_release_and_ignores_one_it_cannot_use() {
        let release = parse_release(&json!({
            "tag_name": "v0.2.0",
            "body": "## New\n- updates",
            "html_url": "https://github.com/mysbryce/fstack/releases/tag/v0.2.0",
            "draft": false,
            "assets": [
                { "name": "fstack-windows-x64.zip", "browser_download_url": "https://github.com/mysbryce/fstack/releases/download/v0.2.0/fstack-windows-x64.zip" },
                { "name": "no-url" },
            ],
        }))
        .unwrap();
        assert_eq!(
            (release.version.as_str(), release.tag.as_str(), release.notes.as_str()),
            ("0.2.0", "v0.2.0", "## New\n- updates")
        );
        assert_eq!(release.url, "https://github.com/mysbryce/fstack/releases/tag/v0.2.0");
        assert_eq!(release.assets.len(), 1);
        // No notes, no assets, and a link that is not GitHub's still make a release the app can show.
        let bare =
            parse_release(&json!({ "tag_name": "0.3.1", "body": null, "html_url": "javascript:alert(1)" })).unwrap();
        assert_eq!(bare.notes, "");
        assert_eq!(bare.url, "https://github.com/mysbryce/fstack/releases/tag/0.3.1");
        assert!(bare.assets.is_empty());
        assert_eq!(parse_release(&json!({ "message": "Not Found" })), None);
        assert_eq!(parse_release(&json!({ "tag_name": "latest" })), None);
        assert_eq!(parse_release(&json!({ "tag_name": "--upload-pack=x" })), None);
        assert_eq!(parse_release(&json!({ "tag_name": "v1.0.0 --force" })), None);
        assert_eq!(parse_release(&Value::Null), None);
    }

    #[test]
    fn picks_the_zip_with_its_checksum_and_only_both() {
        let asset =
            |name: &str| json!({ "name": name, "browser_download_url": format!("https://github.com/x/{name}") });
        let with = |names: &[&str]| {
            parse_release(
                &json!({ "tag_name": "v1.0.0", "assets": names.iter().map(|n| asset(n)).collect::<Vec<_>>() }),
            )
            .unwrap()
        };
        let both = with(&["fstack-windows-x64.zip.sha256", "fstack-windows-x64.zip", "source.zip"]);
        let (zip, sum) = pick_assets(&both, "fstack-windows-x64.zip").unwrap();
        assert_eq!(
            (zip.name.as_str(), sum.name.as_str()),
            ("fstack-windows-x64.zip", "fstack-windows-x64.zip.sha256")
        );
        assert!(pick_assets(&with(&["fstack-windows-x64.zip"]), "fstack-windows-x64.zip").is_none());
        assert!(pick_assets(&with(&["fstack-windows-x64.zip.sha256"]), "fstack-windows-x64.zip").is_none());
        assert!(pick_assets(&both, "fstack-macos-arm64.zip").is_none());
    }

    #[test]
    fn reads_the_hash_from_a_checksum_file() {
        let hash = "0123456789abcdef".repeat(4);
        assert_eq!(
            parse_checksum(&format!("{hash}  fstack-windows-x64.zip\n")),
            Some(hash.clone())
        );
        assert_eq!(
            parse_checksum(&format!("\u{feff}{}\r\n", hash.to_uppercase())),
            Some(hash.clone())
        );
        assert_eq!(parse_checksum(&hash), Some(hash.clone()));
        assert_eq!(parse_checksum(""), None);
        assert_eq!(parse_checksum("not a hash"), None);
        assert_eq!(parse_checksum(&hash[1..]), None);
        assert_eq!(parse_checksum(&format!("{hash}0")), None);
        assert_eq!(parse_checksum(&format!("{}g", &hash[1..])), None);
    }

    #[test]
    fn refuses_an_update_for_the_first_reason_that_applies() {
        let state = |asset, busy| State { asset, busy };
        assert_eq!(refusal(&state(true, false)), None);
        assert_eq!(refusal(&state(false, false)), Some("err.updateNoAsset"));
        assert_eq!(refusal(&state(true, true)), Some("err.updateBusy"));
        assert_eq!(refusal(&state(false, true)), Some("err.updateNoAsset"));
    }
}
