//! GitHub release list (public repo, no token): picks the newest usable release and downloads its three files.
//! Pre-releases count only when the running version is itself a pre-release (test builds see test releases).

use crate::manifest::{MAX_EXE, MAX_MANIFEST, MAX_SIG};
use crate::version::Version;
use apphub_core::json::{self, Json};
use apphub_win::http;

pub const REPO: &str = "JiramatePoo/AppHub";
pub const EXE: &str = "AppHub.exe";
pub const MANIFEST: &str = "AppHub.manifest.json";
pub const SIG: &str = "AppHub.manifest.sig";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub tag: String,
    pub version: Version,
    pub notes: String,
    pub exe_url: String,
    pub manifest_url: String,
    pub sig_url: String,
}

/// The three files of one release, still unverified.
#[derive(Debug, Clone)]
pub struct Files {
    pub manifest: Vec<u8>,
    pub sig: Vec<u8>,
    pub exe: Vec<u8>,
}

fn user_agent() -> String {
    format!("AppHub/{}", apphub_core::VERSION)
}

/// Newest non-draft release with a valid tag and all three files (download URLs inside this repo's release).
pub fn pick(text: &str, include_pre: bool) -> Result<Option<Release>, String> {
    let j = json::parse(text).map_err(|e| format!("GitHub answer not readable ({e})"))?;
    if !matches!(j, Json::Arr(_)) {
        return Err("GitHub answer not a release list".into());
    }
    let mut best: Option<Release> = None;
    for r in j.arr() {
        let flag = |k: &str| matches!(r.get(k), Some(Json::Bool(true)));
        if flag("draft") || (flag("prerelease") && !include_pre) {
            continue;
        }
        let Some(tag) = r.get("tag_name").and_then(Json::str) else {
            continue;
        };
        let Some(version) = tag.strip_prefix('v').and_then(Version::parse) else {
            continue;
        };
        if version.is_pre() && !include_pre {
            continue;
        }
        let prefix = format!("https://github.com/{REPO}/releases/download/{tag}/");
        let url = |name: &str| {
            r.get("assets")?
                .arr()
                .iter()
                .find(|a| a.get("name").and_then(Json::str) == Some(name))
                .and_then(|a| a.get("browser_download_url").and_then(Json::str))
                .filter(|u| u.strip_prefix(prefix.as_str()) == Some(name))
                .map(str::to_string)
        };
        let (Some(exe_url), Some(manifest_url), Some(sig_url)) = (url(EXE), url(MANIFEST), url(SIG)) else {
            continue;
        };
        if best.as_ref().is_some_and(|b| b.version >= version) {
            continue;
        }
        let notes: String = r
            .get("body")
            .and_then(Json::str)
            .unwrap_or("")
            .chars()
            .take(2000)
            .collect();
        best = Some(Release {
            tag: tag.to_string(),
            version,
            notes,
            exe_url,
            manifest_url,
            sig_url,
        });
    }
    Ok(best)
}

/// Asks GitHub for the release list (one API call; 60 an hour per address without a token).
pub fn latest(current: &Version) -> Result<Option<Release>, String> {
    let url = format!("https://api.github.com/repos/{REPO}/releases?per_page=20");
    let body = http::get(&url, "application/vnd.github+json", &user_agent(), 2 * 1024 * 1024)
        .map_err(|e| format!("Couldn't check for updates: {e}."))?;
    let text = String::from_utf8(body).map_err(|_| "GitHub answer not readable".to_string())?;
    pick(&text, current.is_pre())
}

/// Downloads the three files (release downloads do not count against the API limit).
pub fn download(r: &Release) -> Result<Files, String> {
    let ua = user_agent();
    let get = |url: &str, max: usize| {
        http::get(url, "application/octet-stream", &ua, max).map_err(|e| format!("The download failed: {e}."))
    };
    Ok(Files {
        manifest: get(&r.manifest_url, MAX_MANIFEST)?,
        sig: get(&r.sig_url, MAX_SIG)?,
        exe: get(&r.exe_url, MAX_EXE)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rel(tag: &str, pre: bool, draft: bool, assets: &[&str]) -> String {
        let a: Vec<String> = assets
            .iter()
            .map(|n| {
                format!(
                    r#"{{"name":"{n}","browser_download_url":"https://github.com/{REPO}/releases/download/{tag}/{n}"}}"#
                )
            })
            .collect();
        format!(
            r#"{{"tag_name":"{tag}","draft":{draft},"prerelease":{pre},"body":"notes {tag}","assets":[{}]}}"#,
            a.join(",")
        )
    }

    const ALL: [&str; 3] = [EXE, MANIFEST, SIG];

    #[test]
    fn newest_full_release_wins() {
        let list = format!(
            "[{},{},{}]",
            rel("v1.0.0", false, false, &ALL),
            rel("v1.1.0", false, false, &[EXE, MANIFEST]),
            rel("v0.9.0", false, false, &ALL)
        );
        let r = pick(&list, false).unwrap().unwrap();
        assert_eq!(r.tag, "v1.0.0");
        assert!(r.exe_url.ends_with("/v1.0.0/AppHub.exe"));
        assert_eq!(r.notes, "notes v1.0.0");
    }

    #[test]
    fn drafts_and_prereleases() {
        let list = format!(
            "[{},{},{}]",
            rel("v2.0.0", false, true, &ALL),
            rel("v0.0.2-test", true, false, &ALL),
            rel("v0.0.1-test", true, false, &ALL)
        );
        assert_eq!(pick(&list, false).unwrap(), None);
        assert_eq!(pick(&list, true).unwrap().unwrap().tag, "v0.0.2-test");
        assert_eq!(pick("[]", true).unwrap(), None);
        assert!(pick("{\"message\":\"Not Found\"}", true).is_err());
        assert!(pick("<html>", true).is_err());
    }

    #[test]
    fn foreign_urls_and_bad_tags_are_ignored() {
        let evil = rel("v9.0.0", false, false, &ALL).replace("github.com/JiramatePoo/AppHub", "evil.example/x");
        let bad_tag = rel("latest", false, false, &ALL);
        let other_tag = rel("v8.0.0", false, false, &ALL).replace("/download/v8.0.0/", "/download/v1.0.0/");
        let list = format!("[{evil},{bad_tag},{other_tag},{}]", rel("v1.0.0", false, false, &ALL));
        assert_eq!(pick(&list, false).unwrap().unwrap().tag, "v1.0.0");
    }
}
