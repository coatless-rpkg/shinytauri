//! The Bioconductor release for the user's R: reading Bioconductor's
//! `config.yaml` line by line, with no YAML crate, the release rows it
//! gives or the dependency file saved, the choice among them, the
//! repositories that follow from it, BiocVersion, which an install
//! from a release puts first, and the install prompt's list, which
//! counts it or names it as maybe.

use std::cmp::Ordering;
use std::time::Duration;

use reqwest::Client;

use crate::download::error_chain;
use crate::manifest::{BiocRelease, BiocStatus, Bioconductor};
use crate::readiness::format_seconds;
use crate::versions::compare_versions;

/// Where Bioconductor publishes its releases and the R version of each.
pub const BIOC_CONFIG_URL: &str = "https://bioconductor.org/config.yaml";

/// The limit on the whole fetch of [`BIOC_CONFIG_URL`].
pub const BIOC_FETCH_LIMIT: Duration = Duration::from_secs(10);

/// The largest `config.yaml` that is read; a longer one is refused.
pub const BIOC_CONFIG_MAX_BYTES: usize = 1024 * 1024;

/// The line whose following indented lines map each Bioconductor release to
/// its R version.
const MAP_KEY: &str = "r_ver_for_bioc_ver:";

/// What `config.yaml` says, every value kept as text (`"3.10"` must not
/// become `3.1`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BiocConfig {
    /// The current release, such as `3.24`.
    pub release: String,
    /// The development branch, such as `3.25`.
    pub devel: String,
    /// (Bioconductor release, R version) in the file's order.
    pub map: Vec<(String, String)>,
}

/// Reads `config.yaml`. Lines are split with `str::lines()`, which also drops
/// the `\r` of a `\r\n`. The release and devel are the first lines matching
/// `^release_version: "(.*)"` and `^devel_version: "(.*)"`. The map is the
/// lines after the line starting `r_ver_for_bioc_ver:`, up to the first line
/// whose first character is not a space, blank lines skipped; a row is
/// `"<bioc>": "<r>"` with any ` # ...` removed. A row whose two values are not
/// both release numbers is skipped. A missing or bad release or devel, or a
/// map with no rows, is an error.
pub fn parse_config(text: &str) -> Result<BiocConfig, String> {
    let release = version_line(text, "release_version")?;
    let devel = version_line(text, "devel_version")?;
    let map: Vec<(String, String)> = text
        .lines()
        .skip_while(|line| !line.starts_with(MAP_KEY))
        .skip(1)
        .filter(|line| !line.trim().is_empty())
        .take_while(|line| line.starts_with(' '))
        .filter_map(map_row)
        .collect();
    if map.is_empty() {
        return Err(format!("config.yaml has no rows under {MAP_KEY}"));
    }
    Ok(BiocConfig {
        release,
        devel,
        map,
    })
}

/// The value of the first line matching `^<key>: "(.*)"`, the `.*` running
/// to the line's last `"`. It must be a release number.
fn version_line(text: &str, key: &str) -> Result<String, String> {
    let value = text.lines().find_map(|line| {
        let rest = line.strip_prefix(key)?.strip_prefix(": \"")?;
        rest.rfind('"').map(|end| &rest[..end])
    });
    match value {
        Some(value) if valid_release(value) => Ok(value.to_owned()),
        Some(value) => Err(format!(
            "config.yaml's {key} \"{value}\" is not a release number"
        )),
        None => Err(format!("config.yaml has no {key} line")),
    }
}

/// One map row, `"<bioc>": "<r>"` after its ` # ...` is removed, when both
/// values are release numbers.
fn map_row(line: &str) -> Option<(String, String)> {
    let row = line.find(" #").map_or(line, |comment| &line[..comment]);
    let (bioc, r) = row.split_once(':')?;
    let (bioc, r) = (quoted(bioc)?, quoted(r)?);
    (valid_release(bioc) && valid_release(r)).then(|| (bioc.to_owned(), r.to_owned()))
}

/// The text between the double quotes of `"<text>"`, spaces around allowed.
fn quoted(text: &str) -> Option<&str> {
    text.trim().strip_prefix('"')?.strip_suffix('"')
}

/// Whether `text` matches `^[0-9]+\.[0-9]+$`, as every release and R
/// version must before it goes into a repository URL or R code.
pub fn valid_release(text: &str) -> bool {
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    text.split_once('.')
        .is_some_and(|(major, minor)| digits(major) && digits(minor))
}

/// The rows of `cfg`'s map with their status: `Release` when equal to the
/// release, `Devel` when equal to devel, `Future` when newer than devel,
/// else `OutOfDate`.
pub fn rows_from_config(cfg: &BiocConfig) -> Vec<BiocRelease> {
    cfg.map
        .iter()
        .map(|(release, r_version)| {
            let status = if same_version(release, &cfg.release) {
                BiocStatus::Release
            } else {
                match compare_versions(release, &cfg.devel) {
                    Ordering::Equal => BiocStatus::Devel,
                    Ordering::Greater => BiocStatus::Future,
                    Ordering::Less => BiocStatus::OutOfDate,
                }
            };
            BiocRelease {
                release: release.clone(),
                r_version: r_version.clone(),
                status,
            }
        })
        .collect()
}

/// The dependency file's `releases` whose `release` and `r_version` are
/// both release numbers, statuses as written.
pub fn saved_rows(saved: &Bioconductor) -> Vec<BiocRelease> {
    saved
        .releases
        .iter()
        .filter(|row| valid_release(&row.release) && valid_release(&row.r_version))
        .cloned()
        .collect()
}

/// The R minor version of an R version, such as `4.6` from `4.6.2`.
pub fn r_minor(version: &str) -> Option<String> {
    first_two_parts(version)
}

/// The first two parts of a version, such as `3.23` from `3.23.1`, when
/// both are digits.
fn first_two_parts(version: &str) -> Option<String> {
    let mut parts = version.split('.');
    let two = format!("{}.{}", parts.next()?, parts.next()?);
    valid_release(&two).then_some(two)
}

/// The release to install Bioconductor packages from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BiocChoice {
    /// BiocVersion in the install library already names a release for
    /// this R.
    Keep(String),
    /// The `release` row for this R.
    Release(String),
    /// The newest `out-of-date` row for this R.
    OutOfDate(String),
    /// The `devel` row for this R: the development branch.
    Devel(String),
    /// No row for this R.
    NoRelease,
}

/// The choice among the `rows` for `r_minor` (rows whose `r_version` has the
/// same first two parts): (1) `biocversion`'s release, the first two parts of
/// the version in the install library, when a row for this R has it with
/// status `release`, `out-of-date` or `devel`; (2) the `release` row; (3) the
/// newest `out-of-date` row; (4) the `devel` row; (5) none. `Future` and
/// `Unknown` rows are never chosen.
pub fn choose_bioc_release(
    r_minor: &str,
    rows: &[BiocRelease],
    biocversion: Option<&str>,
) -> BiocChoice {
    let Some(minor) = first_two_parts(r_minor) else {
        return BiocChoice::NoRelease;
    };
    let for_r: Vec<&BiocRelease> = rows
        .iter()
        .filter(|row| first_two_parts(&row.r_version).is_some_and(|r| same_version(&r, &minor)))
        .collect();
    let newest = |status: BiocStatus| {
        for_r
            .iter()
            .filter(|row| row.status == status)
            .max_by(|a, b| compare_versions(&a.release, &b.release))
            .map(|row| row.release.clone())
    };
    let kept = biocversion.and_then(first_two_parts).and_then(|installed| {
        for_r.iter().find(|row| {
            let known = matches!(
                row.status,
                BiocStatus::Release | BiocStatus::OutOfDate | BiocStatus::Devel
            );
            known && same_version(&row.release, &installed)
        })
    });
    if let Some(row) = kept {
        BiocChoice::Keep(row.release.clone())
    } else if let Some(release) = newest(BiocStatus::Release) {
        BiocChoice::Release(release)
    } else if let Some(release) = newest(BiocStatus::OutOfDate) {
        BiocChoice::OutOfDate(release)
    } else if let Some(release) = newest(BiocStatus::Devel) {
        BiocChoice::Devel(release)
    } else {
        BiocChoice::NoRelease
    }
}

/// Whether two dotted versions are equal part by part, as numbers.
fn same_version(a: &str, b: &str) -> bool {
    compare_versions(a, b) == Ordering::Equal
}

/// The INFO line for the release `choice` gives R `minor`, the releases
/// read from `source`; `None` for [`BiocChoice::NoRelease`].
pub fn chosen_release_line(choice: &BiocChoice, minor: &str, source: &str) -> Option<String> {
    match choice {
        BiocChoice::Keep(release) => Some(format!(
            "Using Bioconductor {release} for R {minor} (kept from the installed BiocVersion)"
        )),
        BiocChoice::Release(release)
        | BiocChoice::OutOfDate(release)
        | BiocChoice::Devel(release) => Some(format!(
            "Using Bioconductor {release} for R {minor} (releases from {source})"
        )),
        BiocChoice::NoRelease => None,
    }
}

/// `repos`, then the release's software, annotation and experiment
/// repositories, in that order.
pub fn bioc_repos(release: &str, repos: &[String]) -> Vec<String> {
    let base = format!("https://bioconductor.org/packages/{release}");
    let mut all = repos.to_vec();
    all.extend([
        format!("{base}/bioc"),
        format!("{base}/data/annotation"),
        format!("{base}/data/experiment"),
    ]);
    all
}

/// The release in a Bioconductor repository address: `http://` or
/// `https://`, an optional `www.`, `bioconductor.org/packages/`, a release
/// number, then `/`, as in `https://bioconductor.org/packages/3.24/bioc`.
/// Any other address gives `None`.
pub fn bioc_repo_release(url: &str) -> Option<String> {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;
    let rest = rest.strip_prefix("www.").unwrap_or(rest);
    let (release, _) = rest
        .strip_prefix("bioconductor.org/packages/")?
        .split_once('/')?;
    valid_release(release).then(|| release.to_owned())
}

/// The release of the first Bioconductor address in `repos`, if any.
pub fn repos_bioc_release(repos: &[String]) -> Option<String> {
    repos.iter().find_map(|url| bioc_repo_release(url))
}

/// The packages to install: `missing`, with BiocVersion first when they
/// come from Bioconductor `release`, the library's BiocVersion is not from
/// it (`installed`, as `biocversion_release()` gives it; `None` for none),
/// and `missing` does not already hold it. BiocVersion records the release
/// in the library, which a later launch keeps to.
pub fn with_biocversion(
    missing: &[String],
    release: Option<&str>,
    installed: Option<&str>,
) -> Vec<String> {
    let kept = |release: &str| installed.is_some_and(|installed| same_version(installed, release));
    let listed = missing.iter().any(|name| name == "BiocVersion");
    match release {
        Some(release) if !kept(release) && !listed => std::iter::once("BiocVersion".to_owned())
            .chain(missing.iter().cloned())
            .collect(),
        _ => missing.to_vec(),
    }
}

/// What the install prompt lists: the packages it counts, and those it
/// names without counting, which the install adds only if the library
/// lacks them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PromptList {
    /// The packages the prompt counts and lists as `missing`.
    pub listed: Vec<String>,
    /// The packages the prompt names as `maybe`.
    pub maybe: Vec<String>,
}

/// Whether the prompt's list depends on the library's BiocVersion: the app
/// installs from a Bioconductor release, as a per-user `bioconductor` field or
/// an `address` release in its repositories says, and `missing` does not
/// already hold BiocVersion. Its negation is the first step of
/// [`prompt_list`].
pub fn prompt_reads_biocversion(
    missing: &[String],
    per_user: Option<&Bioconductor>,
    address: Option<&str>,
) -> bool {
    let per_user = per_user.is_some_and(|bioc| bioc.per_user);
    (per_user || address.is_some()) && !missing.iter().any(|name| name == "BiocVersion")
}

/// The install prompt's list, with no network
/// (a947dca:inst/electron/backends/native-r.js:292-311): (1) when
/// [`prompt_reads_biocversion`] says no, `missing`; (2) with no BiocVersion
/// `installed`, BiocVersion then `missing`; (3) for a `per_user` app, the
/// release [`choose_bioc_release`] picks among its saved releases for R
/// `r_version`, and when there is no R version, no saved row or no pick,
/// `missing` with BiocVersion as maybe; (4) [`with_biocversion`] of that
/// release, or of the `address` release. `per_user` is the dependency file's
/// field when the gate lets it choose; `installed` is the library's
/// BiocVersion as `biocversion_release()` gives it.
pub fn prompt_list(
    missing: &[String],
    per_user: Option<&Bioconductor>,
    address: Option<&str>,
    installed: Option<&str>,
    r_version: Option<&str>,
) -> PromptList {
    let listed = |listed: Vec<String>| PromptList {
        listed,
        maybe: Vec::new(),
    };
    if !prompt_reads_biocversion(missing, per_user, address) {
        return listed(missing.to_vec());
    }
    let Some(installed) = installed else {
        let first = std::iter::once("BiocVersion".to_owned());
        return listed(first.chain(missing.iter().cloned()).collect());
    };
    let release = match per_user.filter(|bioc| bioc.per_user) {
        Some(bioc) => match saved_pick(bioc, r_version, installed) {
            None => {
                return PromptList {
                    listed: missing.to_vec(),
                    maybe: vec!["BiocVersion".to_owned()],
                };
            }
            picked => picked,
        },
        None => address.map(str::to_owned),
    };
    listed(with_biocversion(
        missing,
        release.as_deref(),
        Some(installed),
    ))
}

/// The release [`choose_bioc_release`] picks for R `r_version` among
/// `bioc`'s saved releases, keeping `installed`'s; `None` when there is no
/// R version, no saved row (which picks nothing) or no pick.
fn saved_pick(bioc: &Bioconductor, r_version: Option<&str>, installed: &str) -> Option<String> {
    let minor = r_minor(r_version?)?;
    match choose_bioc_release(&minor, &saved_rows(bioc), Some(installed)) {
        BiocChoice::Keep(release)
        | BiocChoice::Release(release)
        | BiocChoice::OutOfDate(release)
        | BiocChoice::Devel(release) => Some(release),
        BiocChoice::NoRelease => None,
    }
}

/// The WARN line of a BiocVersion probe that ran past `limit`, as
/// shinyelectron words it.
pub fn biocversion_timeout_line(limit: Duration) -> String {
    let ms = u64::try_from(limit.as_millis()).unwrap_or(u64::MAX);
    format!(
        "R did not report the installed BiocVersion within {}; going on as if it is not installed",
        format_seconds(ms)
    )
}

/// The `install_error` text when no Bioconductor release goes with R
/// `version`, the probed version such as `4.8.0`, or, for `None`,
/// when R's version could not be read.
pub fn no_release_message(version: Option<&str>) -> String {
    match version {
        Some(version) => format!(
            "This app needs Bioconductor packages, but Bioconductor has no release for R {version}. Install an R version that Bioconductor supports, or ask the developer."
        ),
        None => "This app needs Bioconductor packages, but it could not read the version of R, so it cannot tell which Bioconductor release to install from. Check that R starts on this computer, or ask the developer.".to_owned(),
    }
}

/// Fetches and reads `config.yaml` from `url`. A failure is no
/// answer within `limit`, the body included, a status outside 2xx, a body
/// over [`BIOC_CONFIG_MAX_BYTES`], a body that is not UTF-8, or
/// [`parse_config`]'s error; each gives the reason.
pub async fn fetch_config(
    client: &Client,
    url: &str,
    limit: Duration,
) -> Result<BiocConfig, String> {
    let text = tokio::time::timeout(limit, fetch_text(client, url))
        .await
        .map_err(|_| format!("No answer from {url} within {limit:?}"))??;
    parse_config(&text).map_err(|reason| format!("{url}: {reason}"))
}

/// The body of `url` as text, with no time limit of its own. A body over
/// [`BIOC_CONFIG_MAX_BYTES`] is refused by its `Content-Length` before it
/// is read, else as soon as the bytes read pass it.
async fn fetch_text(client: &Client, url: &str) -> Result<String, String> {
    let mut response = client
        .get(url)
        .send()
        .await
        .map_err(|err| error_chain(&err))?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!("{url} answered with status {}", status.as_u16()));
    }
    let too_long = || format!("{url} sent more than 1 MiB");
    let cap = BIOC_CONFIG_MAX_BYTES as u64;
    if response.content_length().is_some_and(|length| length > cap) {
        return Err(too_long());
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|err| error_chain(&err))? {
        if body.len() + chunk.len() > BIOC_CONFIG_MAX_BYTES {
            return Err(too_long());
        }
        body.extend_from_slice(&chunk);
    }
    String::from_utf8(body).map_err(|_| format!("{url} sent a body that is not UTF-8"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pinned_values() {
        assert_eq!(BIOC_CONFIG_URL, "https://bioconductor.org/config.yaml");
        assert_eq!(BIOC_FETCH_LIMIT, Duration::from_secs(10));
        assert_eq!(BIOC_CONFIG_MAX_BYTES, 1_048_576);
    }
}
