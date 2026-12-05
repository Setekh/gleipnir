//! Downloading SDKs, as IntelliJ's "Download JDK" does, for when a machine has none.
//!
//! Each vendor's own release list says what can be installed, and each download is checked against
//! the checksum the vendor publishes, before anything is unpacked:
//!
//! | SDK | Release list | Checksum |
//! | --- | --- | --- |
//! | Go | `go.dev/dl/?mode=json` | sha256 in the list |
//! | Node.js | `nodejs.org/dist/index.json` | the release's `SHASUMS256.txt` |
//! | .NET | the release-metadata index, then the channel's `releases.json` | sha512 in the channel's list |
//! | Odin | GitHub releases | the asset's `digest`, which GitHub computes; none on older releases |
//! | Rust | stable, beta and nightly | `rustup-init`'s published `.sha256`; rustup verifies the toolchain |
//!
//! An SDK goes into the state folder's `sdks/<kind>/<version>`, through a staging folder that only
//! moves into place once the SDK is complete, so a failure leaves nothing half-installed. .NET is
//! taken from its archive rather than `dotnet-install.sh`, so it's verified like the others.
//!
//! Rust is the exception. Its SDK is rustup's `~/.cargo`, whose `cargo` and `rustc` are proxies that
//! find the real toolchain through `RUSTUP_HOME`, and the Rust package's SDK environment only adds
//! to `PATH`. A rustup in a folder of our own would only work with `RUSTUP_HOME` set everywhere,
//! including terminals the person opens, so Rust goes where rustup puts it by default (or where
//! `CARGO_HOME` and `RUSTUP_HOME` say), which is also where Gleipnir already looks for it. When
//! rustup is already there, the toolchain is added to it instead.

use crate::dirs::{expand_home, state_dir};
use crate::env::{Env, is_executable};
use crate::install::{extract, make_executable, run};
use crate::manifest::{ArchiveFormat, SdkSpec};
use crate::sdk::is_sdk_root;
use anyhow::{Context as _, Result, anyhow, bail};
use serde::Deserialize;
use sha2::{Digest, Sha256, Sha512};
use std::fs;
use std::io::{Read, Write as _};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const GO_RELEASES: &str = "https://go.dev/dl/?mode=json";
const NODE_INDEX: &str = "https://nodejs.org/dist/index.json";
const DOTNET_INDEX: &str =
    "https://builds.dotnet.microsoft.com/dotnet/release-metadata/releases-index.json";
const ODIN_RELEASES: &str = "https://api.github.com/repos/odin-lang/Odin/releases?per_page=12";
const RUSTUP_DIST: &str = "https://static.rust-lang.org/rustup/dist";

/// How many of Odin's monthly releases to offer.
const ODIN_RELEASE_COUNT: usize = 6;
/// How many Node.js LTS lines to offer.
const NODE_LTS_LINES: usize = 3;

/// A version of an SDK that can be downloaded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SdkRelease {
    /// The SDK kind, as the package manifests name it: `go`, `node` and so on.
    pub kind: String,
    /// What the SDK's folder is named after: `1.27.4`, `24.23.0`, `dev-2026-12`, `stable`.
    pub version: String,
    /// What the person picks from, like "Node.js 24.23.0 LTS (Krypton)".
    pub label: String,
    pub source: ReleaseSource,
}

/// Where a release comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReleaseSource {
    /// An archive of the whole SDK.
    Archive {
        url: String,
        format: ArchiveFormat,
        checksum: Checksum,
    },
    /// A .NET channel's newest SDK. The channel's list of files and hashes is large, so it's only
    /// read once this release is chosen.
    DotnetChannel {
        releases_json: String,
        sdk_version: String,
    },
    /// A rustup toolchain: `stable`, `beta` or `nightly`.
    Rustup { toolchain: String },
}

/// What a download is checked against.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Checksum {
    Sha256(String),
    Sha512(String),
    /// A sha256 from a checksum file listing every file of the release, as Node.js publishes them.
    ListedSha256 {
        list_url: String,
        file_name: String,
    },
    /// The vendor publishes none, so only HTTPS vouches for the download.
    Unpublished,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Os {
    Linux,
    MacOs,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arch {
    X86_64,
    Aarch64,
}

/// The machine an SDK is for. Each vendor spells it differently.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Platform {
    pub os: Os,
    pub arch: Arch,
}

impl Platform {
    pub fn current() -> Self {
        Self {
            os: if cfg!(target_os = "macos") {
                Os::MacOs
            } else {
                Os::Linux
            },
            arch: if cfg!(target_arch = "aarch64") {
                Arch::Aarch64
            } else {
                Arch::X86_64
            },
        }
    }

    /// Go's `os` and `arch`: `darwin` and `arm64`.
    fn go(self) -> (&'static str, &'static str) {
        let os = match self.os {
            Os::Linux => "linux",
            Os::MacOs => "darwin",
        };
        (os, self.amd64_or_arm64())
    }

    fn amd64_or_arm64(self) -> &'static str {
        match self.arch {
            Arch::X86_64 => "amd64",
            Arch::Aarch64 => "arm64",
        }
    }

    /// Node.js's name in its index's `files`, and in its archives' names.
    fn node(self) -> (&'static str, &'static str) {
        match (self.os, self.arch) {
            (Os::Linux, Arch::X86_64) => ("linux-x64", "linux-x64"),
            (Os::Linux, Arch::Aarch64) => ("linux-arm64", "linux-arm64"),
            (Os::MacOs, Arch::X86_64) => ("osx-x64-tar", "darwin-x64"),
            (Os::MacOs, Arch::Aarch64) => ("osx-arm64-tar", "darwin-arm64"),
        }
    }

    /// .NET's runtime identifier.
    fn dotnet(self) -> &'static str {
        match (self.os, self.arch) {
            (Os::Linux, Arch::X86_64) => "linux-x64",
            (Os::Linux, Arch::Aarch64) => "linux-arm64",
            (Os::MacOs, Arch::X86_64) => "osx-x64",
            (Os::MacOs, Arch::Aarch64) => "osx-arm64",
        }
    }

    /// The start of an Odin release asset's name: `odin-macos-arm64-`.
    fn odin(self) -> String {
        let os = match self.os {
            Os::Linux => "linux",
            Os::MacOs => "macos",
        };
        format!("odin-{os}-{}-", self.amd64_or_arm64())
    }

    /// Rust's target triple, which is also how rustup names toolchain folders.
    pub fn rust_triple(self) -> &'static str {
        match (self.os, self.arch) {
            (Os::Linux, Arch::X86_64) => "x86_64-unknown-linux-gnu",
            (Os::Linux, Arch::Aarch64) => "aarch64-unknown-linux-gnu",
            (Os::MacOs, Arch::X86_64) => "x86_64-apple-darwin",
            (Os::MacOs, Arch::Aarch64) => "aarch64-apple-darwin",
        }
    }
}

/// The SDK kinds Gleipnir can download.
pub const KINDS: &[&str] = &["rust", "go", "node", "dotnet", "odin"];

/// Whether Gleipnir can download this kind of SDK for this machine. Odin stopped publishing
/// builds for Intel Macs.
pub fn can_install(kind: &str) -> bool {
    let platform = Platform::current();
    KINDS.contains(&kind) && !(kind == "odin" && platform == mac_intel())
}

fn mac_intel() -> Platform {
    Platform {
        os: Os::MacOs,
        arch: Arch::X86_64,
    }
}

/// The manifest's description of an SDK kind, from the first package that has one.
pub fn sdk_spec(kind: &str) -> Option<SdkSpec> {
    crate::registry()
        .packages()
        .iter()
        .filter_map(|p| p.manifest.sdk.as_ref())
        .find(|s| s.kind == kind)
        .cloned()
}

/// Where downloaded SDKs go, one folder per kind and version.
pub fn sdks_dir() -> PathBuf {
    state_dir().join("sdks")
}

/// The versions of an SDK there are to download, newest or most recommended first. Asks the
/// vendor, so it blocks on the network.
pub fn available_releases(kind: &str) -> Result<Vec<SdkRelease>> {
    let platform = Platform::current();
    let releases = match kind {
        "go" => go_releases(&fetch_text(GO_RELEASES)?, platform)?,
        "node" => node_releases(&fetch_text(NODE_INDEX)?, platform)?,
        "dotnet" => dotnet_releases(&fetch_text(DOTNET_INDEX)?)?,
        "odin" => odin_releases(&fetch_text(ODIN_RELEASES)?, platform)?,
        "rust" => rust_releases(),
        _ => bail!("Gleipnir can't download a {kind} SDK"),
    };
    if releases.is_empty() {
        bail!("there's no {kind} SDK to download for this machine");
    }
    Ok(releases)
}

/// Downloads and installs an SDK, returning its root, which `sdk::is_sdk_root` accepts. Reports
/// what it's doing through `progress`, as it can take minutes.
pub fn install_sdk(kind: &str, release: &SdkRelease, progress: &dyn Fn(&str)) -> Result<PathBuf> {
    install_sdk_into(
        kind,
        release,
        &sdks_dir(),
        &crate::env::user_env(),
        progress,
    )
}

/// `install_sdk`, into a given folder and with a given environment, which tests use.
pub fn install_sdk_into(
    kind: &str,
    release: &SdkRelease,
    sdks_dir: &Path,
    env: &Env,
    progress: &dyn Fn(&str),
) -> Result<PathBuf> {
    if release.kind != kind {
        bail!("{} is a {} SDK, not {kind}", release.label, release.kind);
    }
    let spec = sdk_spec(kind).ok_or_else(|| anyhow!("there's no SDK kind called {kind}"))?;
    match &release.source {
        ReleaseSource::Archive {
            url,
            format,
            checksum,
        } => install_archive(&spec, release, url, *format, checksum, sdks_dir, progress),
        ReleaseSource::DotnetChannel {
            releases_json,
            sdk_version,
        } => {
            progress("Finding the .NET SDK's download…");
            let (url, checksum) = dotnet_archive(
                &fetch_text(releases_json)?,
                sdk_version,
                Platform::current(),
            )?;
            install_archive(
                &spec,
                release,
                &url,
                ArchiveFormat::TarGz,
                &checksum,
                sdks_dir,
                progress,
            )
        }
        ReleaseSource::Rustup { toolchain } => install_rust(
            &spec,
            toolchain,
            sdks_dir,
            env,
            Platform::current(),
            progress,
        ),
    }
}

// Release lists.

#[derive(Deserialize)]
struct GoRelease {
    version: String,
    stable: bool,
    files: Vec<GoFile>,
}

#[derive(Deserialize)]
struct GoFile {
    filename: String,
    os: String,
    arch: String,
    sha256: String,
    kind: String,
}

/// Go's list holds the newest release of each supported version.
fn go_releases(json: &str, platform: Platform) -> Result<Vec<SdkRelease>> {
    let releases: Vec<GoRelease> =
        serde_json::from_str(json).context("Go's release list isn't what was expected")?;
    let (os, arch) = platform.go();
    Ok(releases
        .into_iter()
        .filter(|r| r.stable)
        .filter_map(|release| {
            let file = release
                .files
                .into_iter()
                .find(|f| f.os == os && f.arch == arch && f.kind == "archive")?;
            let version = release.version.trim_start_matches("go").to_string();
            Some(SdkRelease {
                kind: "go".into(),
                label: format!("Go {version}"),
                version,
                source: ReleaseSource::Archive {
                    url: format!("https://go.dev/dl/{}", file.filename),
                    format: archive_format(&file.filename)?,
                    checksum: Checksum::Sha256(file.sha256),
                },
            })
        })
        .collect())
}

#[derive(Deserialize)]
struct NodeRelease {
    version: String,
    /// `false`, or the LTS line's name.
    lts: serde_json::Value,
    files: Vec<String>,
}

/// The newest release of the newest LTS lines, then of the current line if it's newer than them,
/// as nodejs.org recommends LTS for most people.
fn node_releases(json: &str, platform: Platform) -> Result<Vec<SdkRelease>> {
    let index: Vec<NodeRelease> =
        serde_json::from_str(json).context("Node.js's release index isn't what was expected")?;
    let (index_name, archive_name) = platform.node();
    // The index is newest first, so the first release seen of each major version is its newest.
    let mut newest: Vec<(u64, NodeRelease)> = Vec::new();
    for release in index {
        let version = release.version.trim_start_matches('v');
        // Nightlies and pre-releases have a suffix.
        if version.contains('-') || !release.files.iter().any(|f| f == index_name) {
            continue;
        }
        let Some(major) = version.split('.').next().and_then(|m| m.parse().ok()) else {
            continue;
        };
        if !newest.iter().any(|(m, _)| *m == major) {
            newest.push((major, release));
        }
    }
    newest.sort_by_key(|(major, _)| std::cmp::Reverse(*major));
    let lts_name = |r: &NodeRelease| r.lts.as_str().map(String::from);
    let lts: Vec<&(u64, NodeRelease)> = newest
        .iter()
        .filter(|(_, r)| lts_name(r).is_some())
        .take(NODE_LTS_LINES)
        .collect();
    let newest_lts = lts.first().map_or(0, |(major, _)| *major);
    let current = newest
        .iter()
        .find(|(major, r)| lts_name(r).is_none() && *major > newest_lts);
    Ok(lts
        .into_iter()
        .chain(current)
        .map(|(_, release)| {
            let version = release.version.trim_start_matches('v').to_string();
            let file_name = format!("node-v{version}-{archive_name}.tar.gz");
            let base = format!("https://nodejs.org/dist/v{version}");
            let label = match lts_name(release) {
                Some(line) => format!("Node.js {version} LTS ({line})"),
                None => format!("Node.js {version} Current"),
            };
            SdkRelease {
                kind: "node".into(),
                label,
                version,
                source: ReleaseSource::Archive {
                    url: format!("{base}/{file_name}"),
                    format: ArchiveFormat::TarGz,
                    checksum: Checksum::ListedSha256 {
                        list_url: format!("{base}/SHASUMS256.txt"),
                        file_name,
                    },
                },
            }
        })
        .collect())
}

#[derive(Deserialize)]
struct DotnetIndex {
    #[serde(rename = "releases-index")]
    channels: Vec<DotnetChannel>,
}

#[derive(Deserialize)]
struct DotnetChannel {
    #[serde(rename = "channel-version")]
    channel: String,
    #[serde(rename = "latest-sdk")]
    latest_sdk: String,
    #[serde(rename = "release-type")]
    release_type: String,
    #[serde(rename = "support-phase")]
    support_phase: String,
    #[serde(rename = "releases.json")]
    releases_json: String,
}

/// The supported channels' newest SDKs, leaving out previews and channels past their end of life.
fn dotnet_releases(json: &str) -> Result<Vec<SdkRelease>> {
    let index: DotnetIndex =
        serde_json::from_str(json).context(".NET's release index isn't what was expected")?;
    Ok(index
        .channels
        .into_iter()
        .filter(|c| matches!(c.support_phase.as_str(), "active" | "maintenance"))
        .map(|channel| SdkRelease {
            kind: "dotnet".into(),
            label: format!(
                ".NET {} {} (SDK {})",
                channel.channel,
                channel.release_type.to_uppercase(),
                channel.latest_sdk
            ),
            version: channel.latest_sdk.clone(),
            source: ReleaseSource::DotnetChannel {
                releases_json: channel.releases_json,
                sdk_version: channel.latest_sdk,
            },
        })
        .collect())
}

#[derive(Deserialize)]
struct DotnetReleases {
    releases: Vec<DotnetRelease>,
}

#[derive(Deserialize)]
struct DotnetRelease {
    #[serde(default)]
    sdks: Vec<DotnetSdk>,
    sdk: Option<DotnetSdk>,
}

#[derive(Deserialize)]
struct DotnetSdk {
    version: String,
    files: Vec<DotnetFile>,
}

#[derive(Deserialize)]
struct DotnetFile {
    name: String,
    #[serde(default)]
    rid: String,
    url: String,
    hash: String,
}

/// Finds an SDK version's archive for this machine in a channel's `releases.json`.
fn dotnet_archive(json: &str, sdk_version: &str, platform: Platform) -> Result<(String, Checksum)> {
    let releases: DotnetReleases =
        serde_json::from_str(json).context(".NET's release list isn't what was expected")?;
    let rid = platform.dotnet();
    // A release lists its SDKs in `sdks` and its main one again in `sdk`, sometimes with only one
    // of them giving the files.
    let sdks: Vec<&DotnetSdk> = releases
        .releases
        .iter()
        .flat_map(|r| r.sdks.iter().chain(r.sdk.iter()))
        .filter(|s| s.version == sdk_version)
        .collect();
    if sdks.is_empty() {
        bail!(".NET's release list doesn't have SDK {sdk_version}");
    }
    let file = sdks
        .iter()
        .flat_map(|s| s.files.iter())
        .find(|f| f.rid == rid && f.name.starts_with("dotnet-sdk") && f.name.ends_with(".tar.gz"))
        .ok_or_else(|| anyhow!(".NET SDK {sdk_version} has no download for {rid}"))?;
    Ok((file.url.clone(), Checksum::Sha512(file.hash.clone())))
}

#[derive(Deserialize)]
struct GitHubRelease {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    assets: Vec<GitHubAsset>,
}

#[derive(Deserialize)]
struct GitHubAsset {
    name: String,
    browser_download_url: String,
    /// `sha256:<hex>`, which GitHub has computed for assets uploaded since mid-2025.
    digest: Option<String>,
}

/// Odin's monthly releases, newest first.
fn odin_releases(json: &str, platform: Platform) -> Result<Vec<SdkRelease>> {
    let releases: Vec<GitHubRelease> =
        serde_json::from_str(json).context("Odin's release list isn't what was expected")?;
    let prefix = platform.odin();
    Ok(releases
        .into_iter()
        .filter(|r| !r.draft && !r.prerelease)
        .filter_map(|release| {
            let asset = release
                .assets
                .into_iter()
                .find(|a| a.name.starts_with(&prefix) && archive_format(&a.name).is_some())?;
            let checksum = match asset
                .digest
                .as_deref()
                .and_then(|d| d.strip_prefix("sha256:"))
            {
                Some(hex) => Checksum::Sha256(hex.to_string()),
                None => Checksum::Unpublished,
            };
            Some(SdkRelease {
                kind: "odin".into(),
                label: format!("Odin {}", release.tag_name),
                version: release.tag_name,
                source: ReleaseSource::Archive {
                    format: archive_format(&asset.name)?,
                    url: asset.browser_download_url,
                    checksum,
                },
            })
        })
        .take(ODIN_RELEASE_COUNT)
        .collect())
}

/// rustup's channels. Which version each is comes from rustup when it installs.
fn rust_releases() -> Vec<SdkRelease> {
    [
        ("stable", "Rust stable, with rustup"),
        ("beta", "Rust beta, with rustup"),
        ("nightly", "Rust nightly, with rustup"),
    ]
    .into_iter()
    .map(|(toolchain, label)| SdkRelease {
        kind: "rust".into(),
        version: toolchain.into(),
        label: label.into(),
        source: ReleaseSource::Rustup {
            toolchain: toolchain.into(),
        },
    })
    .collect()
}

fn archive_format(name: &str) -> Option<ArchiveFormat> {
    if name.ends_with(".tar.gz") || name.ends_with(".tgz") {
        Some(ArchiveFormat::TarGz)
    } else if name.ends_with(".zip") {
        Some(ArchiveFormat::Zip)
    } else {
        None
    }
}

// Installing.

/// Downloads, verifies and unpacks an archive into `sdks/<kind>/<version>`.
fn install_archive(
    spec: &SdkSpec,
    release: &SdkRelease,
    url: &str,
    format: ArchiveFormat,
    checksum: &Checksum,
    sdks_dir: &Path,
    progress: &dyn Fn(&str),
) -> Result<PathBuf> {
    check_folder_name(&release.version)?;
    let kind_dir = sdks_dir.join(&spec.kind);
    let final_dir = kind_dir.join(&release.version);
    if is_sdk_root(spec, &final_dir) {
        return Ok(final_dir);
    }
    let staging = kind_dir.join(format!(
        ".{}.installing-{}",
        release.version,
        std::process::id()
    ));
    if staging.exists() {
        fs::remove_dir_all(&staging)?;
    }
    fs::create_dir_all(&staging)?;
    let result = download_and_unpack(spec, release, url, format, checksum, &staging, progress)
        .and_then(|content| {
            if final_dir.exists() {
                fs::remove_dir_all(&final_dir)?;
            }
            fs::rename(&content, &final_dir)?;
            Ok(())
        });
    fs::remove_dir_all(&staging).ok();
    result?;
    Ok(final_dir)
}

/// A version names a folder, and comes from someone else's server, so it can't be a path.
fn check_folder_name(version: &str) -> Result<()> {
    if version.is_empty() || version.starts_with('.') || version.contains(['/', '\\', '\0']) {
        bail!("{version:?} can't be used as a folder name");
    }
    Ok(())
}

/// Returns the folder in `staging` that holds the unpacked SDK.
fn download_and_unpack(
    spec: &SdkSpec,
    release: &SdkRelease,
    url: &str,
    format: ArchiveFormat,
    checksum: &Checksum,
    staging: &Path,
    progress: &dyn Fn(&str),
) -> Result<PathBuf> {
    let expected = match checksum {
        Checksum::ListedSha256 {
            list_url,
            file_name,
        } => {
            progress(&format!("Downloading {}'s checksums…", release.label));
            Checksum::Sha256(listed_sha256(&fetch_text(list_url)?, file_name)?)
        }
        other => other.clone(),
    };
    let archive = staging.join("download");
    let actual = download(url, &archive, &expected, &|done, total| {
        progress(&download_progress(&release.label, done, total));
    })?;
    match (&expected, actual) {
        (Checksum::Sha256(want) | Checksum::Sha512(want), Some(got))
            if !want.eq_ignore_ascii_case(&got) =>
        {
            bail!(
                "the download's checksum is wrong (expected {want}, got {got}), so it wasn't installed"
            );
        }
        _ => {}
    }
    progress(&format!("Unpacking {}…", release.label));
    let unpacked = staging.join("unpacked");
    fs::create_dir_all(&unpacked)?;
    extract(fs::File::open(&archive)?, format, &unpacked)?;
    fs::remove_file(&archive).ok();
    let content = single_folder(&unpacked)?.unwrap_or(unpacked);
    if !is_sdk_root(spec, &content) {
        bail!("the download doesn't contain {}", spec.binary);
    }
    Ok(content)
}

/// The one folder an archive holds everything in, as Go's `go/` and Node's `node-v24…/` do.
/// .NET's archive has no such folder.
fn single_folder(dir: &Path) -> Result<Option<PathBuf>> {
    let entries: Vec<fs::DirEntry> = fs::read_dir(dir)?.collect::<Result<_, _>>()?;
    Ok(match entries.as_slice() {
        [only] if only.file_type()?.is_dir() => Some(only.path()),
        _ => None,
    })
}

/// Finds a file's hash in a `SHASUMS256.txt`, whose lines are `<hex>  <file name>`.
fn listed_sha256(list: &str, file_name: &str) -> Result<String> {
    list.lines()
        .filter_map(|line| line.split_once(char::is_whitespace))
        .find(|(_, name)| name.trim().trim_start_matches(['*', '.', '/']) == file_name)
        .map(|(hash, _)| hash.to_string())
        .ok_or_else(|| anyhow!("the release's checksums don't list {file_name}"))
}

fn download_progress(label: &str, done: u64, total: Option<u64>) -> String {
    const MB: u64 = 1024 * 1024;
    match total {
        Some(total) => format!(
            "Downloading {label}… {} of {} MB",
            done / MB,
            total.div_ceil(MB)
        ),
        None => format!("Downloading {label}… {} MB", done / MB),
    }
}

/// An HTTP client that gives up on a server that stops answering, but not on a long download.
fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(30)))
        .timeout_per_read(Some(Duration::from_secs(60)))
        .build()
        .into()
}

/// Opens a URL for reading, with its length if known. `file://` works too, which is how tests
/// avoid the network.
fn open_url(url: &str) -> Result<(Box<dyn Read>, Option<u64>)> {
    if let Some(path) = url.strip_prefix("file://") {
        let file = fs::File::open(path).with_context(|| format!("can't read {path}"))?;
        let length = file.metadata().ok().map(|m| m.len());
        return Ok((Box::new(file), length));
    }
    let response = agent()
        .get(url)
        .call()
        .with_context(|| format!("couldn't download {url}"))?;
    let headers = response.headers();
    // A compressed response is unpacked as it's read, so its length isn't what arrives.
    let length = headers
        .get("content-length")
        .filter(|_| !headers.contains_key("content-encoding"))
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse().ok());
    Ok((Box::new(response.into_body().into_reader()), length))
}

fn fetch_text(url: &str) -> Result<String> {
    let (mut reader, _) = open_url(url)?;
    let mut text = String::new();
    reader
        .read_to_string(&mut text)
        .with_context(|| format!("couldn't read {url}"))?;
    Ok(text)
}

enum Hasher {
    Sha256(Sha256),
    Sha512(Sha512),
    None,
}

impl Hasher {
    fn new(checksum: &Checksum) -> Self {
        match checksum {
            Checksum::Sha512(_) => Self::Sha512(Sha512::new()),
            Checksum::Sha256(_) | Checksum::ListedSha256 { .. } => Self::Sha256(Sha256::new()),
            Checksum::Unpublished => Self::None,
        }
    }

    fn update(&mut self, bytes: &[u8]) {
        match self {
            Self::Sha256(h) => h.update(bytes),
            Self::Sha512(h) => h.update(bytes),
            Self::None => {}
        }
    }

    fn finish(self) -> Option<String> {
        let hex = |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02x}")).collect();
        match self {
            Self::Sha256(h) => Some(hex(&h.finalize())),
            Self::Sha512(h) => Some(hex(&h.finalize())),
            Self::None => None,
        }
    }
}

/// Streams a download to a file, hashing it on the way, so an SDK of hundreds of megabytes
/// never has to fit in memory. Returns the hash the checksum asks for.
fn download(
    url: &str,
    to: &Path,
    checksum: &Checksum,
    progress: &dyn Fn(u64, Option<u64>),
) -> Result<Option<String>> {
    const REPORT_EVERY: u64 = 1024 * 1024;
    let (mut reader, total) = open_url(url)?;
    let mut file = fs::File::create(to)?;
    let mut hasher = Hasher::new(checksum);
    let mut buffer = vec![0; 256 * 1024];
    let (mut done, mut reported) = (0u64, 0u64);
    progress(0, total);
    loop {
        let read = reader
            .read(&mut buffer)
            .with_context(|| format!("the download from {url} was cut short"))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        file.write_all(&buffer[..read])?;
        done += read as u64;
        if done - reported >= REPORT_EVERY {
            reported = done;
            progress(done, total);
        }
    }
    file.flush()?;
    if total.is_some_and(|total| total != done) {
        bail!("the download from {url} was cut short");
    }
    Ok(hasher.finish())
}

/// Where rustup keeps its own files: `CARGO_HOME` and `RUSTUP_HOME`, or their defaults.
fn rustup_homes(env: &Env) -> (PathBuf, PathBuf) {
    let folder = |var: &str, default: &str| {
        env.get(var)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| match env.get("HOME") {
                Some(home) => Path::new(home).join(default),
                None => expand_home(&format!("~/{default}")),
            })
    };
    (
        folder("CARGO_HOME", ".cargo"),
        folder("RUSTUP_HOME", ".rustup"),
    )
}

/// Installs a Rust toolchain with rustup, getting rustup first if it isn't there. See the module's
/// documentation for why this doesn't go into Gleipnir's own folder.
fn install_rust(
    spec: &SdkSpec,
    toolchain: &str,
    sdks_dir: &Path,
    env: &Env,
    platform: Platform,
    progress: &dyn Fn(&str),
) -> Result<PathBuf> {
    check_folder_name(toolchain)?;
    let (cargo_home, rustup_home) = rustup_homes(env);
    let mut env = env.clone();
    env.set("CARGO_HOME", cargo_home.to_string_lossy());
    env.set("RUSTUP_HOME", rustup_home.to_string_lossy());
    let rustup = cargo_home.join("bin/rustup");
    if is_executable(&rustup) {
        progress(&format!("Installing Rust {toolchain} with rustup…"));
        let mut command = Command::new(&rustup);
        command.args(["toolchain", "install", toolchain, "--profile", "default"]);
        env.apply(&mut command);
        run(&mut command, "rustup")?;
        // A toolchain's own folder holds the real cargo, which works without rustup's proxies.
        let root = rustup_home
            .join("toolchains")
            .join(format!("{toolchain}-{}", platform.rust_triple()));
        if !is_sdk_root(spec, &root) {
            bail!("rustup finished, but there's no {}", root.display());
        }
        return Ok(root);
    }

    let staging = sdks_dir
        .join("rust")
        .join(format!(".rustup-init-{}", std::process::id()));
    fs::create_dir_all(&staging)?;
    let result = (|| {
        let url = format!("{RUSTUP_DIST}/{}/rustup-init", platform.rust_triple());
        progress("Downloading rustup…");
        let expected = listed_sha256(&fetch_text(&format!("{url}.sha256"))?, "rustup-init")?;
        let init = staging.join("rustup-init");
        let actual = download(&url, &init, &Checksum::Sha256(expected.clone()), &|_, _| {})?;
        if actual.as_deref() != Some(expected.as_str()) {
            bail!("rustup-init's checksum is wrong, so it wasn't run");
        }
        make_executable(&init)?;
        progress(&format!(
            "Installing Rust {toolchain} into {}…",
            cargo_home.display()
        ));
        let mut command = Command::new(&init);
        command.args([
            "-y",
            "--no-modify-path",
            "--profile",
            "default",
            "--default-toolchain",
            toolchain,
        ]);
        env.apply(&mut command);
        run(&mut command, "rustup-init")
    })();
    fs::remove_dir_all(&staging).ok();
    result?;
    if !is_sdk_root(spec, &cargo_home) {
        bail!(
            "rustup finished, but there's no {}",
            cargo_home.join(&spec.binary).display()
        );
    }
    Ok(cargo_home)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt as _;

    const LINUX_X64: Platform = Platform {
        os: Os::Linux,
        arch: Arch::X86_64,
    };
    const MAC_ARM: Platform = Platform {
        os: Os::MacOs,
        arch: Arch::Aarch64,
    };

    const GO_JSON: &str = r#"[
      {"version": "go1.27.4", "stable": true, "files": [
        {"filename": "go1.27.4.src.tar.gz", "os": "", "arch": "", "version": "go1.27.4", "sha256": "aa", "size": 1, "kind": "source"},
        {"filename": "go1.27.4.darwin-arm64.tar.gz", "os": "darwin", "arch": "arm64", "version": "go1.27.4", "sha256": "bb", "size": 1, "kind": "archive"},
        {"filename": "go1.27.4.darwin-arm64.pkg", "os": "darwin", "arch": "arm64", "version": "go1.27.4", "sha256": "cc", "size": 1, "kind": "installer"},
        {"filename": "go1.27.4.linux-amd64.tar.gz", "os": "linux", "arch": "amd64", "version": "go1.27.4", "sha256": "dd", "size": 1, "kind": "archive"}
      ]},
      {"version": "go1.28rc1", "stable": false, "files": [
        {"filename": "go1.28rc1.linux-amd64.tar.gz", "os": "linux", "arch": "amd64", "version": "go1.28rc1", "sha256": "ee", "size": 1, "kind": "archive"}
      ]},
      {"version": "go1.26.11", "stable": true, "files": [
        {"filename": "go1.26.11.linux-amd64.tar.gz", "os": "linux", "arch": "amd64", "version": "go1.26.11", "sha256": "ff", "size": 1, "kind": "archive"}
      ]}
    ]"#;

    #[test]
    fn go_offers_its_stable_archives_for_this_platform() {
        let linux = go_releases(GO_JSON, LINUX_X64).unwrap();
        let versions: Vec<&str> = linux.iter().map(|r| r.version.as_str()).collect();
        assert_eq!(versions, ["1.27.4", "1.26.11"]);
        assert_eq!(linux[0].label, "Go 1.27.4");
        assert_eq!(
            linux[0].source,
            ReleaseSource::Archive {
                url: "https://go.dev/dl/go1.27.4.linux-amd64.tar.gz".into(),
                format: ArchiveFormat::TarGz,
                checksum: Checksum::Sha256("dd".into()),
            }
        );
        // Only one release has a Mac archive, and the installer package isn't it.
        let mac = go_releases(GO_JSON, MAC_ARM).unwrap();
        assert_eq!(mac.len(), 1);
        assert!(matches!(
            &mac[0].source,
            ReleaseSource::Archive { url, checksum: Checksum::Sha256(hash), .. }
                if url.ends_with("darwin-arm64.tar.gz") && hash == "bb"
        ));
    }

    const NODE_JSON: &str = r#"[
      {"version": "v27.0.0-nightly2026", "date": "2026-11-25", "files": ["linux-x64", "osx-arm64-tar"], "lts": false},
      {"version": "v27.1.0", "date": "2026-11-20", "files": ["linux-x64", "osx-arm64-tar"], "lts": false},
      {"version": "v26.14.0", "date": "2026-11-30", "files": ["linux-x64", "osx-arm64-tar"], "lts": "Lithium"},
      {"version": "v26.13.0", "date": "2026-10-30", "files": ["linux-x64", "osx-arm64-tar"], "lts": "Lithium"},
      {"version": "v25.9.0", "date": "2026-03-31", "files": ["linux-x64", "osx-arm64-tar"], "lts": false},
      {"version": "v24.23.0", "date": "2026-11-30", "files": ["linux-x64", "osx-arm64-tar"], "lts": "Krypton"},
      {"version": "v22.23.5", "date": "2026-11-11", "files": ["linux-x64"], "lts": "Jod"},
      {"version": "v20.20.2", "date": "2026-03-24", "files": ["linux-x64", "osx-arm64-tar"], "lts": "Iron"}
    ]"#;

    #[test]
    fn node_offers_the_newest_lts_lines_first_then_current() {
        let releases = node_releases(NODE_JSON, LINUX_X64).unwrap();
        let labels: Vec<&str> = releases.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "Node.js 26.14.0 LTS (Lithium)",
                "Node.js 24.23.0 LTS (Krypton)",
                "Node.js 22.23.5 LTS (Jod)",
                "Node.js 27.1.0 Current",
            ]
        );
        assert_eq!(
            releases[0].source,
            ReleaseSource::Archive {
                url: "https://nodejs.org/dist/v26.14.0/node-v26.14.0-linux-x64.tar.gz".into(),
                format: ArchiveFormat::TarGz,
                checksum: Checksum::ListedSha256 {
                    list_url: "https://nodejs.org/dist/v26.14.0/SHASUMS256.txt".into(),
                    file_name: "node-v26.14.0-linux-x64.tar.gz".into(),
                },
            }
        );
        // Node 22 has no Mac build in this index, so the next LTS line takes its place.
        let mac = node_releases(NODE_JSON, MAC_ARM).unwrap();
        let versions: Vec<&str> = mac.iter().map(|r| r.version.as_str()).collect();
        assert_eq!(versions, ["26.14.0", "24.23.0", "20.20.2", "27.1.0"]);
        assert!(matches!(
            &mac[0].source,
            ReleaseSource::Archive { url, .. } if url.ends_with("node-v26.14.0-darwin-arm64.tar.gz")
        ));
    }

    #[test]
    fn node_checksums_are_found_in_its_shasums_file() {
        let list = "aaa  node-v24.0.0-darwin-arm64.tar.gz\nbbb  node-v24.0.0-linux-x64.tar.gz\n";
        assert_eq!(
            listed_sha256(list, "node-v24.0.0-linux-x64.tar.gz").unwrap(),
            "bbb"
        );
        assert!(listed_sha256(list, "node-v24.0.0-linux-x64.tar.xz").is_err());
        // rustup's has one line, naming the file with a `*./` in front.
        assert_eq!(
            listed_sha256("ccc *./rustup-init\n", "rustup-init").unwrap(),
            "ccc"
        );
    }

    const DOTNET_INDEX_JSON: &str = r#"{"releases-index": [
      {"channel-version": "11.0", "latest-sdk": "11.0.100", "release-type": "sts", "support-phase": "active", "releases.json": "https://example.com/11.0/releases.json"},
      {"channel-version": "12.0", "latest-sdk": "12.0.100-preview.1", "release-type": "lts", "support-phase": "preview", "releases.json": "https://example.com/12.0/releases.json"},
      {"channel-version": "10.0", "latest-sdk": "10.0.404", "release-type": "lts", "support-phase": "active", "releases.json": "https://example.com/10.0/releases.json"},
      {"channel-version": "8.0", "latest-sdk": "8.0.428", "release-type": "lts", "support-phase": "eol", "releases.json": "https://example.com/8.0/releases.json"}
    ]}"#;

    #[test]
    fn dotnet_offers_its_supported_channels() {
        let releases = dotnet_releases(DOTNET_INDEX_JSON).unwrap();
        let labels: Vec<&str> = releases.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                ".NET 11.0 STS (SDK 11.0.100)",
                ".NET 10.0 LTS (SDK 10.0.404)"
            ]
        );
        assert_eq!(releases[1].version, "10.0.404");
    }

    const DOTNET_RELEASES_JSON: &str = r#"{"releases": [
      {"release-version": "10.0.15",
       "sdk": {"version": "10.0.404", "files": [
         {"name": "dotnet-sdk-linux-x64.tar.gz", "rid": "linux-x64", "url": "https://example.com/sdk-404-linux-x64.tar.gz", "hash": "abc"},
         {"name": "dotnet-sdk-linux-musl-x64.tar.gz", "rid": "linux-musl-x64", "url": "https://example.com/musl.tar.gz", "hash": "def"},
         {"name": "dotnet-sdk-osx-arm64.pkg", "rid": "osx-arm64", "url": "https://example.com/sdk.pkg", "hash": "123"},
         {"name": "dotnet-sdk-osx-arm64.tar.gz", "rid": "osx-arm64", "url": "https://example.com/sdk-404-osx-arm64.tar.gz", "hash": "456"}
       ]},
       "sdks": [
         {"version": "10.0.404", "files": []},
         {"version": "10.0.115", "files": [
           {"name": "dotnet-sdk-linux-x64.tar.gz", "rid": "linux-x64", "url": "https://example.com/sdk-115.tar.gz", "hash": "789"}
         ]}
       ]}
    ]}"#;

    #[test]
    fn a_dotnet_sdk_is_found_in_its_channel_with_its_sha512() {
        assert_eq!(
            dotnet_archive(DOTNET_RELEASES_JSON, "10.0.404", MAC_ARM).unwrap(),
            (
                "https://example.com/sdk-404-osx-arm64.tar.gz".to_string(),
                Checksum::Sha512("456".into())
            )
        );
        assert_eq!(
            dotnet_archive(DOTNET_RELEASES_JSON, "10.0.115", LINUX_X64)
                .unwrap()
                .0,
            "https://example.com/sdk-115.tar.gz"
        );
        assert!(dotnet_archive(DOTNET_RELEASES_JSON, "9.0.100", LINUX_X64).is_err());
    }

    const ODIN_JSON: &str = r#"[
      {"tag_name": "dev-2026-12", "draft": false, "prerelease": false, "assets": [
        {"name": "odin-linux-amd64-dev-2026-12.tar.gz", "browser_download_url": "https://example.com/linux-amd64.tar.gz", "digest": "sha256:aaaa"},
        {"name": "odin-macos-arm64-dev-2026-12.tar.gz", "browser_download_url": "https://example.com/macos-arm64.tar.gz", "digest": "sha256:bbbb"},
        {"name": "odin-windows-amd64-dev-2026-12.zip", "browser_download_url": "https://example.com/windows.zip", "digest": "sha256:cccc"}
      ]},
      {"tag_name": "dev-2027-01-rc", "draft": false, "prerelease": true, "assets": [
        {"name": "odin-linux-amd64-dev-2027-01-rc.tar.gz", "browser_download_url": "https://example.com/rc.tar.gz"}
      ]},
      {"tag_name": "dev-2024-01", "draft": false, "prerelease": false, "assets": [
        {"name": "odin-ubuntu-amd64-dev-2024-01.zip", "browser_download_url": "https://example.com/ubuntu.zip"},
        {"name": "odin-linux-amd64-dev-2024-01.zip", "browser_download_url": "https://example.com/old-linux.zip", "digest": null}
      ]}
    ]"#;

    #[test]
    fn odin_offers_its_releases_with_githubs_digest_when_there_is_one() {
        let linux = odin_releases(ODIN_JSON, LINUX_X64).unwrap();
        assert_eq!(linux.len(), 2, "the pre-release isn't offered");
        assert_eq!(linux[0].label, "Odin dev-2026-12");
        assert_eq!(
            linux[0].source,
            ReleaseSource::Archive {
                url: "https://example.com/linux-amd64.tar.gz".into(),
                format: ArchiveFormat::TarGz,
                checksum: Checksum::Sha256("aaaa".into()),
            }
        );
        assert_eq!(
            linux[1].source,
            ReleaseSource::Archive {
                url: "https://example.com/old-linux.zip".into(),
                format: ArchiveFormat::Zip,
                checksum: Checksum::Unpublished,
            }
        );
        let mac = odin_releases(ODIN_JSON, MAC_ARM).unwrap();
        assert_eq!(mac.len(), 1);
        let intel = odin_releases(ODIN_JSON, mac_intel()).unwrap();
        assert!(intel.is_empty());
    }

    #[test]
    fn rust_offers_rustups_channels_and_each_platform_has_a_triple() {
        let releases = rust_releases();
        let versions: Vec<&str> = releases.iter().map(|r| r.version.as_str()).collect();
        assert_eq!(versions, ["stable", "beta", "nightly"]);
        assert_eq!(LINUX_X64.rust_triple(), "x86_64-unknown-linux-gnu");
        assert_eq!(MAC_ARM.rust_triple(), "aarch64-apple-darwin");
        assert_eq!(
            Platform {
                os: Os::Linux,
                arch: Arch::Aarch64
            }
            .rust_triple(),
            "aarch64-unknown-linux-gnu"
        );
        assert_eq!(mac_intel().rust_triple(), "x86_64-apple-darwin");
    }

    #[test]
    fn every_kind_that_can_be_downloaded_has_a_manifest() {
        for kind in KINDS {
            assert!(sdk_spec(kind).is_some(), "{kind}");
        }
        assert!(!can_install("java"));
        assert!(can_install("go"));
    }

    fn sha256_hex(bytes: &[u8]) -> String {
        Sha256::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    /// A Go-like SDK archive: everything in one `go/` folder, with `bin/go` executable.
    fn go_archive() -> Vec<u8> {
        let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(
            Vec::new(),
            flate2::Compression::fast(),
        ));
        let script = b"#!/bin/sh\necho go version go1.99.0 test\n";
        let mut header = tar::Header::new_gnu();
        header.set_size(script.len() as u64);
        header.set_mode(0o755);
        header.set_cksum();
        builder
            .append_data(&mut header, "go/bin/go", &script[..])
            .unwrap();
        let mut header = tar::Header::new_gnu();
        header.set_size(3);
        header.set_mode(0o644);
        header.set_cksum();
        builder
            .append_data(&mut header, "go/VERSION", &b"1.0"[..])
            .unwrap();
        builder.into_inner().unwrap().finish().unwrap()
    }

    fn go_release(url: String, checksum: Checksum) -> SdkRelease {
        SdkRelease {
            kind: "go".into(),
            version: "1.99.0".into(),
            label: "Go 1.99.0".into(),
            source: ReleaseSource::Archive {
                url,
                format: ArchiveFormat::TarGz,
                checksum,
            },
        }
    }

    #[test]
    fn a_verified_archive_installs_as_an_sdk_without_its_top_folder() {
        let dir = tempfile::tempdir().unwrap();
        let archive = go_archive();
        let path = dir.path().join("go.tar.gz");
        fs::write(&path, &archive).unwrap();
        let release = go_release(
            format!("file://{}", path.display()),
            Checksum::Sha256(sha256_hex(&archive)),
        );
        let sdks = dir.path().join("sdks");
        let messages = std::cell::RefCell::new(Vec::new());
        let root = install_sdk_into("go", &release, &sdks, &Env::new(), &|m| {
            messages.borrow_mut().push(m.to_string())
        })
        .unwrap();
        assert_eq!(root, sdks.join("go/1.99.0"));
        let spec = sdk_spec("go").unwrap();
        assert!(is_sdk_root(&spec, &root));
        assert_eq!(
            crate::sdk::read_version(&spec, &root).as_deref(),
            Some("1.99.0")
        );
        let messages = messages.into_inner();
        assert!(
            messages[0].starts_with("Downloading Go 1.99.0…"),
            "{messages:?}"
        );
        assert!(messages.iter().any(|m| m.starts_with("Unpacking")));
        // Only the SDK is left: no staging folder, no archive.
        let left: Vec<_> = fs::read_dir(sdks.join("go")).unwrap().collect();
        assert_eq!(left.len(), 1);
        // Installing it again finds it there.
        assert_eq!(
            install_sdk_into("go", &release, &sdks, &Env::new(), &|_| {}).unwrap(),
            root
        );
    }

    #[test]
    fn an_archive_with_the_wrong_checksum_leaves_nothing_behind() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("go.tar.gz");
        fs::write(&path, go_archive()).unwrap();
        let sdks = dir.path().join("sdks");
        let release = go_release(
            format!("file://{}", path.display()),
            Checksum::Sha256("0".repeat(64)),
        );
        let error = install_sdk_into("go", &release, &sdks, &Env::new(), &|_| {}).unwrap_err();
        assert!(format!("{error:#}").contains("checksum"), "{error:#}");
        assert_eq!(fs::read_dir(sdks.join("go")).unwrap().count(), 0);

        // A listed checksum is looked up in its list, and sha512 works too.
        let list = dir.path().join("SHASUMS256.txt");
        let archive = go_archive();
        fs::write(&list, format!("{}  go.tar.gz\n", sha256_hex(&archive))).unwrap();
        let listed = go_release(
            format!("file://{}", path.display()),
            Checksum::ListedSha256 {
                list_url: format!("file://{}", list.display()),
                file_name: "go.tar.gz".into(),
            },
        );
        install_sdk_into("go", &listed, &sdks, &Env::new(), &|_| {}).unwrap();
        fs::remove_dir_all(&sdks).unwrap();
        let sha512: String = Sha512::digest(&archive)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let release = go_release(
            format!("file://{}", path.display()),
            Checksum::Sha512(sha512),
        );
        install_sdk_into("go", &release, &sdks, &Env::new(), &|_| {}).unwrap();
    }

    #[test]
    fn an_archive_without_the_sdk_binary_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let archive = go_archive();
        let path = dir.path().join("go.tar.gz");
        fs::write(&path, &archive).unwrap();
        let mut release = go_release(
            format!("file://{}", path.display()),
            Checksum::Sha256(sha256_hex(&archive)),
        );
        // Node's binary is bin/node, which this archive doesn't have.
        release.kind = "node".into();
        let sdks = dir.path().join("sdks");
        let error = install_sdk_into("node", &release, &sdks, &Env::new(), &|_| {}).unwrap_err();
        assert!(format!("{error:#}").contains("bin/node"), "{error:#}");
        assert!(!sdks.join("node/1.99.0").exists());
        // A version from a server can't send the install elsewhere.
        release.version = "../escape".into();
        assert!(install_sdk_into("node", &release, &sdks, &Env::new(), &|_| {}).is_err());
        // Nor can a release be installed as another kind.
        assert!(install_sdk_into("go", &release, &sdks, &Env::new(), &|_| {}).is_err());
    }

    #[test]
    fn with_rustup_already_there_the_toolchain_is_added_to_it() {
        let dir = tempfile::tempdir().unwrap();
        let (cargo_home, rustup_home) = (dir.path().join("cargo"), dir.path().join("rustup"));
        // A fake rustup that makes the toolchain folder rustup would.
        let toolchain = rustup_home
            .join("toolchains")
            .join(format!("beta-{}", Platform::current().rust_triple()));
        let rustup = cargo_home.join("bin/rustup");
        fs::create_dir_all(rustup.parent().unwrap()).unwrap();
        fs::write(
            &rustup,
            format!(
                "#!/bin/sh\n[ \"$1 $2 $3\" = 'toolchain install beta' ] || exit 1\n\
                 [ \"$RUSTUP_HOME\" = '{}' ] || exit 2\n\
                 mkdir -p '{}/bin' && printf '#!/bin/sh\\n' > '{}/bin/cargo' && chmod +x '{}/bin/cargo'\n",
                rustup_home.display(),
                toolchain.display(),
                toolchain.display(),
                toolchain.display()
            ),
        )
        .unwrap();
        fs::set_permissions(&rustup, fs::Permissions::from_mode(0o755)).unwrap();
        let env = Env::from_pairs([
            ("PATH", "/usr/bin:/bin"),
            ("CARGO_HOME", cargo_home.to_str().unwrap()),
            ("RUSTUP_HOME", rustup_home.to_str().unwrap()),
        ]);
        let beta = rust_releases().remove(1);
        let root =
            install_sdk_into("rust", &beta, &dir.path().join("sdks"), &env, &|_| {}).unwrap();
        assert_eq!(root, toolchain);
    }

    #[test]
    fn rustup_lives_where_the_environment_says_or_in_home() {
        let env = Env::from_pairs([("HOME", "/h")]);
        assert_eq!(
            rustup_homes(&env),
            (PathBuf::from("/h/.cargo"), PathBuf::from("/h/.rustup"))
        );
        let env = Env::from_pairs([("HOME", "/h"), ("CARGO_HOME", "/c"), ("RUSTUP_HOME", "")]);
        assert_eq!(
            rustup_homes(&env),
            (PathBuf::from("/c"), PathBuf::from("/h/.rustup"))
        );
    }

    /// The vendors' real lists, to check the parsing still matches them:
    /// cargo test -p gleipnir-packages -- --ignored --nocapture real_release_lists
    #[test]
    #[ignore]
    fn real_release_lists() {
        for kind in KINDS {
            let releases = available_releases(kind).unwrap();
            println!(
                "{kind}: {:?}",
                releases.iter().map(|r| &r.label).collect::<Vec<_>>()
            );
            assert!(!releases.is_empty());
        }
    }
}
