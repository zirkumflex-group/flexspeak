//! What a GitHub release says it contains, and whether it may be mirrored at all.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

use crate::Error;

/// The repository whose releases are mirrored.
pub const REPOSITORY: &str = "zirkumflex-group/flexspeak";
/// What the app downloads (apps/desktop/src/updater.rs). Nothing else is mirrored.
pub const ASSETS: [&str; 4] = [
    "Flexspeak-windows-x64.zip",
    "Flexspeak-macos-arm64.dmg",
    "Flexspeak-linux-x64.pkg.tar.zst",
    "Flexspeak-linux-x64.tar.gz",
];
/// The release's own list of SHA-256 digests, checked against GitHub's.
pub const CHECKSUMS: &str = "SHA256SUMS.txt";
/// Every download address, the checksums' included, must be on GitHub.
const GITHUB: &str = "https://github.com/";

/// One file to mirror, with the digest both GitHub and the checksums file must agree on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub size: u64,
    /// Lowercase hex SHA-256.
    pub digest: String,
}

/// A release that may be mirrored: its tag, where its checksums are and what to copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub tag: String,
    pub sums_url: String,
    pub assets: Vec<Asset>,
}

/// The sort key of a build tag, `v<major>.<minor>.<patch>-build.<number>`, or `None` for any
/// other name. Only names of this shape are mirrored, served or pruned, so a tag can never
/// name a path outside the mirror.
pub fn tag_key(tag: &str) -> Option<[u64; 4]> {
    let (version, build) = tag.strip_prefix('v')?.split_once("-build.")?;
    let mut parts = version.split('.');
    let mut key = [0; 4];
    for slot in key.iter_mut().take(3) {
        *slot = number(parts.next()?)?;
    }
    if parts.next().is_some() {
        return None;
    }
    key[3] = number(build)?;
    Some(key)
}

/// A run of ASCII digits as a number; leading zeros are allowed, as in the tag pattern.
fn number(text: &str) -> Option<u64> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// Whether `text` is exactly 64 hex digits, lowercase only unless `any_case`.
fn is_sha256_hex(text: &str, any_case: bool) -> bool {
    text.len() == 64
        && text.bytes().all(|byte| {
            byte.is_ascii_digit()
                || matches!(byte, b'a'..=b'f')
                || (any_case && matches!(byte, b'A'..=b'F'))
        })
}

/// The `<sha256>  <name>` lines of a checksums file. A name listed twice is unusable, so it is
/// left out however its digests compare.
pub fn checksums(text: &str) -> HashMap<String, String> {
    let mut sums = HashMap::new();
    let mut seen = HashSet::new();
    for line in text.lines() {
        let line = line.trim();
        let Some((digest, rest)) = line.split_once(char::is_whitespace) else {
            continue;
        };
        let rest = rest.trim_start();
        if rest.is_empty() {
            continue;
        }
        let digest = digest.to_lowercase();
        // `sha256sum --binary` marks names with a `*`.
        let name = rest.trim_start_matches('*').to_owned();
        if !seen.insert(name.clone()) {
            sums.remove(&name);
            continue;
        }
        if is_sha256_hex(&digest, false) {
            sums.insert(name, digest);
        }
    }
    sums
}

/// JSON truthiness: a `draft` or `prerelease` of any true-ish value counts as set.
fn truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(value)) => *value,
        Some(Value::Number(number)) => number.as_f64() != Some(0.0),
        Some(Value::String(text)) => !text.is_empty(),
        Some(Value::Array(items)) => !items.is_empty(),
        Some(Value::Object(fields)) => !fields.is_empty(),
    }
}

/// Checks a release from GitHub's API and says what to mirror from it. Anything unexpected
/// (a draft, a prerelease, a tag of another shape, a file still uploading, no digest from
/// GitHub, an address off GitHub, a package listed twice) is an error and nothing is copied.
pub fn plan(release: &Value) -> Result<Plan, Error> {
    let tag = release
        .get("tag_name")
        .and_then(Value::as_str)
        .unwrap_or("");
    if truthy(release.get("draft")) || truthy(release.get("prerelease")) || tag_key(tag).is_none() {
        return Err(Error::new(format!(
            "The latest release {tag:?} is not a published build tag."
        )));
    }
    let assets = release
        .get("assets")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let name_of = |asset: &Value| asset.get("name").and_then(Value::as_str).map(str::to_owned);
    let sums: Vec<&Value> = assets
        .iter()
        .filter(|asset| name_of(asset).as_deref() == Some(CHECKSUMS))
        .collect();
    let [sums] = sums[..] else {
        return Err(Error::new(format!("{tag} has no single {CHECKSUMS}.")));
    };
    let sums_url = sums
        .get("browser_download_url")
        .and_then(Value::as_str)
        .unwrap_or("");
    if !sums_url.starts_with(GITHUB) {
        return Err(Error::new(format!(
            "{tag}: unexpected download address for {CHECKSUMS}."
        )));
    }

    let mut wanted: Vec<Asset> = Vec::new();
    for asset in assets {
        let Some(name) = name_of(asset).filter(|name| ASSETS.contains(&name.as_str())) else {
            continue;
        };
        if asset.get("state").and_then(Value::as_str) != Some("uploaded") {
            return Err(Error::new(format!("{tag}: {name} is still uploading.")));
        }
        let digest = asset.get("digest").and_then(Value::as_str).unwrap_or("");
        let Some(digest) = digest
            .strip_prefix("sha256:")
            .filter(|hex| is_sha256_hex(hex, true))
        else {
            return Err(Error::new(format!(
                "{tag}: GitHub reports no SHA-256 for {name}."
            )));
        };
        let url = asset
            .get("browser_download_url")
            .and_then(Value::as_str)
            .unwrap_or("");
        if !url.starts_with(GITHUB) {
            return Err(Error::new(format!(
                "{tag}: unexpected download address for {name}."
            )));
        }
        let Some(size) = asset.get("size").and_then(Value::as_u64) else {
            return Err(Error::new(format!(
                "{tag}: GitHub reports no size for {name}."
            )));
        };
        wanted.push(Asset {
            name,
            url: url.to_owned(),
            size,
            digest: digest.to_lowercase(),
        });
    }
    let names: HashSet<&str> = wanted.iter().map(|asset| asset.name.as_str()).collect();
    if names.len() != wanted.len() {
        return Err(Error::new(format!("{tag} lists a package twice.")));
    }
    if wanted.is_empty() {
        return Err(Error::new(format!(
            "{tag} has no packages the app downloads."
        )));
    }
    Ok(Plan {
        tag: tag.to_owned(),
        sums_url: sums_url.to_owned(),
        assets: wanted,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use serde_json::{Value, json};

    use super::*;

    pub const ZIP: &str = "Flexspeak-windows-x64.zip";

    pub fn sha256_hex(data: &[u8]) -> String {
        crate::hex(aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, data).as_ref())
    }

    /// A release as GitHub's API describes it: one package the app downloads, one it doesn't,
    /// and the checksums. `overrides` replace fields of the package.
    pub fn release(tag: &str, payload: &[u8], overrides: Value) -> Value {
        let mut asset = json!({
            "name": ZIP,
            "state": "uploaded",
            "size": payload.len(),
            "digest": format!("sha256:{}", sha256_hex(payload)),
            "browser_download_url": format!("https://github.com/x/releases/download/{tag}/{ZIP}"),
        });
        for (key, value) in overrides.as_object().cloned().unwrap_or_default() {
            asset[key] = value;
        }
        json!({
            "tag_name": tag,
            "draft": false,
            "prerelease": false,
            "assets": [
                asset,
                {"name": "Flexspeak-windows-x64.exe", "state": "uploaded", "size": 1, "digest": null,
                 "browser_download_url": "https://github.com/x/exe"},
                {"name": CHECKSUMS, "state": "uploaded", "size": 1,
                 "browser_download_url": "https://github.com/x/sums"},
            ],
        })
    }

    pub fn good() -> Value {
        release("v0.1.0-build.9", b"zip bytes", json!({}))
    }

    #[test]
    fn only_published_build_tags_with_digests_are_mirrored() {
        let with = |key: &str, value: Value| {
            let mut release = good();
            release[key] = value;
            release
        };
        let bad = [
            release("../etc", b"zip bytes", json!({})),
            release("nightly", b"zip bytes", json!({})),
            with("draft", json!(true)),
            with("prerelease", json!(true)),
            release("v0.1.0-build.9", b"zip bytes", json!({"digest": null})),
            release("v0.1.0-build.9", b"zip bytes", json!({"state": "new"})),
            release(
                "v0.1.0-build.9",
                b"zip bytes",
                json!({"browser_download_url": "https://example.com/x.zip"}),
            ),
        ];
        for release in bad {
            assert!(plan(&release).is_err(), "{release}");
        }
        let plan = plan(&good()).unwrap();
        assert_eq!(plan.tag, "v0.1.0-build.9");
        assert_eq!(plan.sums_url, "https://github.com/x/sums");
        assert_eq!(plan.assets.len(), 1, "only what the app downloads");
        assert_eq!(plan.assets[0].digest, sha256_hex(b"zip bytes"));
    }

    #[test]
    fn a_package_listed_twice_or_none_at_all_is_refused() {
        let mut twice = good();
        let package = twice["assets"][0].clone();
        twice["assets"].as_array_mut().unwrap().push(package);
        assert!(plan(&twice).unwrap_err().to_string().contains("twice"));

        let mut none = good();
        none["assets"].as_array_mut().unwrap().remove(0);
        assert!(plan(&none).unwrap_err().to_string().contains("no packages"));

        let mut no_sums = good();
        no_sums["assets"].as_array_mut().unwrap().pop();
        assert!(
            plan(&no_sums)
                .unwrap_err()
                .to_string()
                .contains("no single")
        );
    }

    #[test]
    fn build_tags_sort_by_their_numbers() {
        assert_eq!(tag_key("v0.1.0-build.10"), Some([0, 1, 0, 10]));
        assert!(tag_key("v0.1.0-build.10") > tag_key("v0.1.0-build.9"));
        assert!(tag_key("v1.0.0-build.1") > tag_key("v0.9.9-build.99"));
        for bad in [
            "",
            "v",
            "0.1.0-build.1",
            "v0.1-build.1",
            "v0.1.0.0-build.1",
            "v0.1.0-build.",
            "v0.1.0-build.1/x",
        ] {
            assert_eq!(tag_key(bad), None, "{bad}");
        }
    }

    #[test]
    fn checksums_ignore_names_listed_twice() {
        let (a, b) = ("a".repeat(64), "b".repeat(64));
        let text = format!("{a}  one\n{b} *two\n{a}  two\nnot a line\n");
        assert_eq!(checksums(&text), HashMap::from([("one".to_owned(), a)]));
    }
}
