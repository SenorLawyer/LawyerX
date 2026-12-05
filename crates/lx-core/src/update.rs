//! Updates from the project's GitHub releases (ShareX's GitHubUpdateChecker): the newest
//! release for the chosen channel, compared with the running version. Development builds are
//! the rolling `dev` release that CI rebuilds from `main`, told apart by their commit.
//!
//! Every package is listed in the release's `SHA256SUMS.txt`; a download is only used when
//! its hash matches.

use std::io::Read;
use std::time::Duration;

pub const OWNER: &str = "SenorLawyer";
pub const REPO: &str = "LawyerX";
/// The rolling development build's tag.
pub const DEV_TAG: &str = "dev";
pub const SUMS: &str = "SHA256SUMS.txt";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channel {
    Release,
    PreRelease,
    /// Install dev build.
    Dev,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub size: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub tag: String,
    pub name: String,
    pub prerelease: bool,
    pub page: String,
    /// The commit it was built from (dev builds say it in their notes).
    pub commit: Option<String>,
    pub assets: Vec<Asset>,
}

impl Release {
    /// The Windows x64 package.
    pub fn package(&self) -> Option<&Asset> {
        self.assets.iter().find(|a| a.name.ends_with("-windows-x64.zip"))
    }

    pub fn sums(&self) -> Option<&Asset> {
        self.assets.iter().find(|a| a.name == SUMS)
    }

    /// What the update message shows as the latest version.
    pub fn version_text(&self) -> String {
        match (self.tag.as_str(), &self.commit) {
            (DEV_TAG, Some(c)) => format!("dev ({})", &c[..c.len().min(7)]),
            (t, _) => t.trim_start_matches('v').to_string(),
        }
    }
}

/// The GitHub API's release list.
pub fn parse_releases(json: &str) -> Result<Vec<Release>, String> {
    let v: serde_json::Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let list = v.as_array().ok_or("not a release list")?;
    let s = |r: &serde_json::Value, k: &str| r.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
    Ok(list
        .iter()
        .filter(|r| !r.get("draft").and_then(|d| d.as_bool()).unwrap_or(false))
        .map(|r| {
            let body = s(r, "body");
            Release {
                tag: s(r, "tag_name"),
                name: s(r, "name"),
                prerelease: r.get("prerelease").and_then(|p| p.as_bool()).unwrap_or(false),
                page: s(r, "html_url"),
                commit: commit_in(&body),
                assets: r
                    .get("assets")
                    .and_then(|a| a.as_array())
                    .map(|a| a.iter().map(|x| Asset { name: s(x, "name"), url: s(x, "browser_download_url"), size: x.get("size").and_then(|n| n.as_u64()).unwrap_or(0) }).collect())
                    .unwrap_or_default(),
            }
        })
        .collect())
}

/// "Commit: <40 hex>" in a release's notes.
fn commit_in(body: &str) -> Option<String> {
    body.lines().find_map(|l| l.trim().strip_prefix("Commit:")).map(|c| c.trim().to_string()).filter(|c| c.len() == 40 && c.chars().all(|ch| ch.is_ascii_hexdigit()))
}

/// A version as `major.minor.patch` with an optional pre-release part (`1.2.0-beta.2`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    pub nums: [u64; 3],
    pub pre: Option<String>,
}

impl Version {
    pub fn parse(s: &str) -> Option<Version> {
        let s = s.trim().trim_start_matches('v');
        let s = s.split('+').next()?;
        let (core, pre) = match s.split_once('-') {
            Some((c, p)) => (c, Some(p.to_string())),
            None => (s, None),
        };
        let mut nums = [0u64; 3];
        let parts: Vec<&str> = core.split('.').collect();
        if parts.is_empty() || parts.len() > 3 {
            return None;
        }
        for (i, p) in parts.iter().enumerate() {
            nums[i] = p.parse().ok()?;
        }
        Some(Version { nums, pre })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Version {
    /// SemVer precedence: a pre-release comes before its release; pre-release parts compare
    /// numerically when both are numbers.
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        use std::cmp::Ordering::*;
        self.nums.cmp(&other.nums).then_with(|| match (&self.pre, &other.pre) {
            (None, None) => Equal,
            (None, Some(_)) => Greater,
            (Some(_), None) => Less,
            (Some(a), Some(b)) => {
                let (pa, pb): (Vec<&str>, Vec<&str>) = (a.split('.').collect(), b.split('.').collect());
                for (x, y) in pa.iter().zip(&pb) {
                    let o = match (x.parse::<u64>(), y.parse::<u64>()) {
                        (Ok(m), Ok(n)) => m.cmp(&n),
                        (Ok(_), Err(_)) => Less,
                        (Err(_), Ok(_)) => Greater,
                        _ => x.cmp(y),
                    };
                    if o != Equal {
                        return o;
                    }
                }
                pa.len().cmp(&pb.len())
            }
        })
    }
}

/// The running build: its version, and for a dev build its commit.
#[derive(Clone, Debug, PartialEq)]
pub struct Current {
    pub version: String,
    pub commit: Option<String>,
    pub dev: bool,
}

/// The release to offer, if one is newer than `current` on `channel`.
pub fn newer<'a>(releases: &'a [Release], current: &Current, channel: Channel) -> Option<&'a Release> {
    if channel == Channel::Dev {
        let dev = releases.iter().find(|r| r.tag == DEV_TAG && r.package().is_some())?;
        return match (&dev.commit, &current.commit) {
            (Some(a), Some(b)) if a.eq_ignore_ascii_case(b) => None,
            _ => Some(dev),
        };
    }
    let mine = Version::parse(&current.version)?;
    releases
        .iter()
        .filter(|r| r.tag != DEV_TAG && r.package().is_some() && (channel == Channel::PreRelease || !r.prerelease))
        .filter_map(|r| Version::parse(&r.tag).map(|v| (v, r)))
        .filter(|(v, _)| *v > mine)
        .max_by(|a, b| a.0.cmp(&b.0))
        .map(|(_, r)| r)
}

/// The hash `SHA256SUMS.txt` gives for `file` (lower-case hex).
pub fn expected_hash(sums: &str, file: &str) -> Option<String> {
    sums.lines().find_map(|l| {
        let mut it = l.split_whitespace();
        let (hash, name) = (it.next()?, it.next()?);
        (name.trim_start_matches('*') == file && hash.len() == 64).then(|| hash.to_ascii_lowercase())
    })
}

fn agent(timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .proxy(crate::net::proxy())
        .tls_config(crate::net::tls())
        .timeout_global(Some(timeout))
        .user_agent(concat!("LawyerX/", env!("CARGO_PKG_VERSION")))
        .build()
        .into()
}

/// The repository's releases, newest first (unauthenticated: 60 requests an hour per address).
pub fn fetch() -> Result<Vec<Release>, String> {
    let url = format!("https://api.github.com/repos/{OWNER}/{REPO}/releases?per_page=30");
    let mut r = agent(Duration::from_secs(20)).get(&url).header("Accept", "application/vnd.github+json").call().map_err(|e| e.to_string())?;
    let body = r.body_mut().read_to_string().map_err(|e| e.to_string())?;
    parse_releases(&body)
}

/// Downloads `url` (at most `limit` bytes), calling `progress` with the fraction done.
pub fn download(url: &str, limit: u64, mut progress: impl FnMut(f64)) -> Result<Vec<u8>, String> {
    let mut r = agent(Duration::from_secs(600)).get(url).call().map_err(|e| e.to_string())?;
    let total = r.headers().get("content-length").and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
    let mut reader = r.body_mut().with_config().limit(limit).reader();
    let mut out = Vec::with_capacity(total.min(limit) as usize);
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = reader.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        out.extend_from_slice(&buf[..n]);
        if total > 0 {
            progress(out.len() as f64 / total as f64);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const JSON: &str = r#"[
        {"tag_name":"dev","name":"Development build","prerelease":true,"draft":false,"html_url":"https://github.com/SenorLawyer/LawyerX/releases/tag/dev","body":"Built from main.\nCommit: 0123456789abcdef0123456789abcdef01234567\n","assets":[{"name":"LawyerX-dev-0123456-windows-x64.zip","browser_download_url":"https://x/dev.zip","size":5},{"name":"SHA256SUMS.txt","browser_download_url":"https://x/sums","size":1}]},
        {"tag_name":"v0.3.0-beta.2","name":"","prerelease":true,"draft":false,"html_url":"","body":"","assets":[{"name":"LawyerX-0.3.0-beta.2-windows-x64.zip","browser_download_url":"https://x/b2.zip","size":5}]},
        {"tag_name":"v0.2.0","name":"","prerelease":false,"draft":false,"html_url":"","body":"","assets":[{"name":"LawyerX-0.2.0-windows-x64.zip","browser_download_url":"https://x/2.zip","size":5}]},
        {"tag_name":"v9.0.0","name":"","prerelease":false,"draft":true,"html_url":"","body":"","assets":[{"name":"LawyerX-9.0.0-windows-x64.zip","browser_download_url":"https://x/9.zip","size":5}]},
        {"tag_name":"v0.1.5","name":"","prerelease":false,"draft":false,"html_url":"","body":"","assets":[]}
    ]"#;

    fn cur(v: &str, commit: Option<&str>) -> Current {
        Current { version: v.into(), commit: commit.map(str::to_string), dev: commit.is_some() }
    }

    #[test]
    fn the_channel_picks_the_newest_release_with_a_package() {
        let r = parse_releases(JSON).unwrap();
        assert_eq!(r.len(), 4, "drafts are not offered");
        assert_eq!(newer(&r, &cur("0.1.0", None), Channel::Release).unwrap().tag, "v0.2.0");
        assert_eq!(newer(&r, &cur("0.1.0", None), Channel::PreRelease).unwrap().tag, "v0.3.0-beta.2");
        assert!(newer(&r, &cur("0.2.0", None), Channel::Release).is_none());
        assert!(newer(&r, &cur("0.3.0", None), Channel::PreRelease).is_none());
        // Development build: offered unless it is the commit running.
        let dev = newer(&r, &cur("0.1.0", Some("0123456789abcdef0123456789abcdef01234567")), Channel::Dev);
        assert!(dev.is_none());
        let dev = newer(&r, &cur("0.1.0", Some("ffffffffffffffffffffffffffffffffffffffff")), Channel::Dev).unwrap();
        assert_eq!((dev.version_text(), dev.package().unwrap().url.as_str()), ("dev (0123456)".to_string(), "https://x/dev.zip"));
        assert!(newer(&r, &cur("0.1.0", None), Channel::Dev).is_some());
    }

    #[test]
    fn versions_order_as_semver() {
        let v = |s| Version::parse(s).unwrap();
        assert!(v("1.0.0") > v("1.0.0-rc.1"));
        assert!(v("1.0.0-beta.11") > v("1.0.0-beta.2"));
        assert!(v("1.0.0-beta") < v("1.0.0-beta.1"));
        assert!(v("v1.2") == v("1.2.0"));
        assert!(v("1.10.0") > v("1.9.9"));
        assert!(Version::parse("dev").is_none());
    }

    #[test]
    fn checksums_are_read_from_the_sums_file() {
        let h = "a".repeat(64);
        let sums = format!("{h}  LawyerX-0.2.0-windows-x64.zip\n{}  *other.zip\n", "B".repeat(64));
        assert_eq!(expected_hash(&sums, "LawyerX-0.2.0-windows-x64.zip").as_deref(), Some(h.as_str()));
        assert_eq!(expected_hash(&sums, "other.zip").unwrap(), "b".repeat(64));
        assert!(expected_hash(&sums, "missing.zip").is_none());
    }
}
