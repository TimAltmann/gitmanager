use serde::Deserialize;
#[cfg(windows)]
pub mod install;

const RELEASES: &str = "https://github.com/TimAltmann/gitmanager/releases";

#[derive(Debug, Clone)]
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
pub struct Asset {
    pub url: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Deserialize)]
struct GithubAsset {
    name: String,
    browser_download_url: Option<String>,
    size: Option<u64>,
    digest: Option<String>,
}

fn release_asset(tag: &str, assets: Vec<GithubAsset>) -> Option<Asset> {
    let name = format!("gitmanager-{tag}-windows-gnu.exe");
    let asset = assets.into_iter().find(|a| a.name == name)?;
    let url = asset.browser_download_url?;
    if url != format!("{RELEASES}/download/{tag}/{name}") {
        return None;
    }
    let size = asset.size.filter(|n| (1..=256 * 1024 * 1024).contains(n))?;
    let sha256 = asset.digest.as_deref()?.strip_prefix("sha256:")?;
    if sha256.len() != 64 || !sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some(Asset {
        url,
        size,
        sha256: sha256.to_ascii_lowercase(),
    })
}

#[cfg(any(windows, test))]
impl Asset {
    /// Stream directly to disk. Never write more than the advertised size.
    fn copy_verified(
        &self,
        mut source: impl std::io::Read,
        mut dest: impl std::io::Write,
        mut progress: impl FnMut(u64) -> bool,
    ) -> std::io::Result<()> {
        use ring::digest::{Context, SHA256};
        use std::io::{Error, ErrorKind};
        let mut hash = Context::new(&SHA256);
        let mut written = 0;
        let mut buffer = [0; 65536];
        loop {
            let n = source.read(&mut buffer)?;
            if n == 0 {
                break;
            }
            written += n as u64;
            if written > self.size {
                return Err(ErrorKind::InvalidData.into());
            }
            hash.update(&buffer[..n]);
            dest.write_all(&buffer[..n])?;
            if !progress(written) {
                return Err(ErrorKind::Interrupted.into());
            }
        }
        let actual: String = hash
            .finish()
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        if written != self.size || actual != self.sha256 {
            return Err(Error::new(ErrorKind::InvalidData, "SHA-256"));
        }
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct UpdateInfo {
    pub latest_version: String,
    pub current_version: String,
    pub url: String,
    pub body: Option<String>,
    pub asset: Option<Asset>,
}

#[derive(Deserialize)]
struct GithubRelease {
    tag_name: String,
    html_url: String,
    body: Option<String>,
    draft: Option<bool>,
    prerelease: Option<bool>,
    #[serde(default)]
    assets: Vec<GithubAsset>,
}

pub(crate) fn normalize_version(v: &str) -> String {
    // Außen trimmen (Präfix-Erkennung), genau ein v/V-Präfix strippen,
    // Rest trimmen (robuste Tags wie "v 1.2.3").
    let trimmed = v.trim();
    trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed)
        .trim()
        .to_string()
}

/// Validiert die lokale Binary-Version rein lokal (kein Netzwerk).
/// Muss VOR jedem Netzwerk-Request laufen, damit eine kaputte
/// CARGO_PKG_VERSION sofort (statt nach 5s-Timeout) als Err kommt.
fn validate_current_version(current_version: &str) -> Result<semver::Version, String> {
    let current_norm = normalize_version(current_version);
    semver::Version::parse(&current_norm).map_err(|e| format!("Binary semver ungültig: {e}"))
}

fn github_request_error(e: ureq::Error) -> String {
    match e {
        ureq::Error::StatusCode(403) => {
            "GitHub API Rate-Limit erreicht (403) – später erneut versuchen".to_string()
        }
        ureq::Error::StatusCode(code) => {
            format!("GitHub-Request fehlgeschlagen: HTTP {code}")
        }
        other => format!("GitHub-Request fehlgeschlagen: {other}"),
    }
}

pub fn check_for_update_result(current_version: &str) -> Result<Option<UpdateInfo>, String> {
    // Use a short timeout to not block startup
    let url = "https://api.github.com/repos/TimAltmann/gitmanager/releases/latest";
    // Lokale Version zuerst validieren: spart bis zu 5s Timeout bei kaputter Version.
    let current_ver = validate_current_version(current_version)?;
    let mut resp = ureq::get(url)
        .header("User-Agent", "gitmanager")
        .header("Accept", "application/vnd.github.v3+json")
        .config()
        .https_only(true)
        .timeout_global(Some(std::time::Duration::from_secs(5)))
        .build()
        .call()
        .map_err(github_request_error)?;

    // Nur für 2xx-non-200 / ungefolgte 3xx erreichbar (4xx/5xx kommen als
    // Err(StatusCode) aus call() und landen in github_request_error).
    if resp.status() != 200 {
        return Err(format!("GitHub-Status {} (erwartet 200)", resp.status()));
    }

    let release: GithubRelease = resp
        .body_mut()
        .read_json()
        .map_err(|e| format!("Release-JSON ungültig: {e}"))?;
    release.update(current_version, &current_ver)
}

impl GithubRelease {
    fn update(
        self,
        current_version: &str,
        current_ver: &semver::Version,
    ) -> Result<Option<UpdateInfo>, String> {
        // Ignore drafts and prereleases
        if self.draft.unwrap_or(false) || self.prerelease.unwrap_or(false) {
            return Ok(None);
        }

        let latest_raw = self.tag_name;
        let latest_norm = normalize_version(&latest_raw);

        // Parse semver; bei Parse-Fehler kein Update (nicht lexikalisch raten)
        let latest_ver = semver::Version::parse(&latest_norm)
            .map_err(|e| format!("Tag semver ungültig: {e}"))?;

        if latest_ver.pre.is_empty() && latest_ver.cmp_precedence(current_ver).is_gt() {
            // Older releases cannot signal successful startup to the helper.
            let asset = if latest_ver
                .cmp_precedence(&semver::Version::new(0, 1, 5))
                .is_gt()
            {
                release_asset(&latest_raw, self.assets)
            } else {
                None
            };
            let url = if self.html_url.starts_with(&format!("{RELEASES}/tag/")) {
                self.html_url
            } else {
                format!("{RELEASES}/latest")
            };
            Ok(Some(UpdateInfo {
                latest_version: latest_raw,
                current_version: current_version.to_string(),
                url,
                asset,
                body: self.body,
            }))
        } else {
            Ok(None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_strips_v() {
        assert_eq!(normalize_version("v0.0.4"), "0.0.4");
        assert_eq!(normalize_version("V1.2.3"), "1.2.3");
        assert_eq!(normalize_version("0.1.0"), "0.1.0");
        assert_eq!(normalize_version(" v0.0.4 "), "0.0.4");
        // Leerzeichen nach Präfix (robuste Tags) mittimmen:
        assert_eq!(normalize_version("v 1.2.3"), "1.2.3");
    }

    #[test]
    fn version_compare_newer() {
        let current = "0.0.4";
        let latest = "v0.0.5";
        // Kein Netzwerk im Unit-Test: nur lokale normalize + semver-Logik prüfen
        let latest_norm = normalize_version(latest);
        let current_norm = normalize_version(current);
        let l = semver::Version::parse(&latest_norm).unwrap();
        let c = semver::Version::parse(&current_norm).unwrap();
        assert!(l > c);
    }

    #[test]
    fn version_compare_same_no_update() {
        let latest_norm = normalize_version("v0.0.4");
        let current_norm = normalize_version("0.0.4");
        let l = semver::Version::parse(&latest_norm).unwrap();
        let c = semver::Version::parse(&current_norm).unwrap();
        assert!(!(l > c));
    }

    #[test]
    fn result_returns_error_on_invalid_current_semver() {
        // M2: Fehler müssen als Err mit Kontext kommen, nicht still None.
        // Ungültige Version muss SOFORT (ohne Netzwerk) als "Binary semver"-Err kommen.
        // validate_current_version ist rein lokal und damit netzunabhängig testbar:
        let err = validate_current_version("not-a-version").unwrap_err();
        assert!(
            err.contains("Binary semver"),
            "expected Binary-semver error, got: {err}"
        );
        assert!(validate_current_version("0.1.1").is_ok());
        assert!(validate_current_version("v0.0.4").is_ok());
        // Und der Wrapper muss denselben Fehler liefern, ohne je auf Netzwerk zu warten:
        let err2 = check_for_update_result("not-a-version").unwrap_err();
        assert!(
            err2.contains("Binary semver"),
            "expected early Binary-semver error, got: {err2}"
        );
    }
}

#[cfg(test)]
mod update_tests;
