use anyhow::{Context, Result, bail};
use flate2::read::GzDecoder;
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Cursor, ErrorKind, Read, Write},
    path::{Component, Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tempfile::Builder;

pub const DEFAULT_REPO: &str = "jinzer0/token-usage";
pub const DEFAULT_API_BASE: &str = "https://api.github.com";
pub const DEFAULT_DOWNLOAD_BASE: &str = "https://github.com";
const BIN_NAME: &str = "token-usage";
const CHECKSUM_ASSET_NAME: &str = "SHA256SUMS";
const MAX_METADATA_BYTES: u64 = 2 * 1024 * 1024;
const MAX_ARCHIVE_BYTES: u64 = 128 * 1024 * 1024;
const MAX_BINARY_BYTES: u64 = 128 * 1024 * 1024;
const METADATA_TIMEOUT: Duration = Duration::from_secs(30);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum ArchiveFormat {
    TarGz,
    Zip,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct TargetSpec {
    pub triple: &'static str,
    pub archive: ArchiveFormat,
    pub binary_name: &'static str,
}

impl TargetSpec {
    pub fn current() -> Result<Self> {
        detect_target(std::env::consts::OS, std::env::consts::ARCH)
    }

    pub fn archive_name(&self, tag: &str) -> String {
        match self.archive {
            ArchiveFormat::TarGz => format!("{BIN_NAME}-{tag}-{}.tar.gz", self.triple),
            ArchiveFormat::Zip => format!("{BIN_NAME}-{tag}-{}.zip", self.triple),
        }
    }
}

pub fn detect_target(os: &str, arch: &str) -> Result<TargetSpec> {
    match (os, arch) {
        ("linux", "x86_64") => Ok(TargetSpec {
            triple: "x86_64-unknown-linux-gnu",
            archive: ArchiveFormat::TarGz,
            binary_name: BIN_NAME,
        }),
        ("linux", "aarch64") => Ok(TargetSpec {
            triple: "aarch64-unknown-linux-gnu",
            archive: ArchiveFormat::TarGz,
            binary_name: BIN_NAME,
        }),
        ("macos", "aarch64") => Ok(TargetSpec {
            triple: "aarch64-apple-darwin",
            archive: ArchiveFormat::TarGz,
            binary_name: BIN_NAME,
        }),
        ("macos", "x86_64") => Ok(TargetSpec {
            triple: "x86_64-apple-darwin",
            archive: ArchiveFormat::TarGz,
            binary_name: BIN_NAME,
        }),
        ("windows", "x86_64") => Ok(TargetSpec {
            triple: "x86_64-pc-windows-msvc",
            archive: ArchiveFormat::Zip,
            binary_name: "token-usage.exe",
        }),
        _ => bail!(
            "unsupported platform for prebuilt release binaries: {os} {arch} \
             (supported: Linux x86_64/aarch64, macOS x86_64/aarch64, Windows x86_64)"
        ),
    }
}

#[derive(Debug, Clone, Default, Eq, PartialEq)]
pub struct UpdateOptions {
    pub version: Option<String>,
    pub check: bool,
    pub force: bool,
}

#[derive(Debug, Clone)]
pub struct UpdateConfig {
    pub repo: String,
    pub api_base: String,
    pub download_base: String,
    pub current_version: String,
    pub target: TargetSpec,
    pub install_path: PathBuf,
}

impl UpdateConfig {
    pub fn for_current_exe() -> Result<Self> {
        let current_exe =
            std::env::current_exe().context("failed to determine current executable path")?;
        let install_path = fs::canonicalize(&current_exe).unwrap_or(current_exe);
        Ok(Self {
            repo: DEFAULT_REPO.to_string(),
            api_base: DEFAULT_API_BASE.to_string(),
            download_base: DEFAULT_DOWNLOAD_BASE.to_string(),
            current_version: env!("CARGO_PKG_VERSION").to_string(),
            target: TargetSpec::current()?,
            install_path,
        })
    }
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub enum UpdateOutcome {
    AlreadyUpToDate {
        current: Version,
    },
    NewerThanRelease {
        current: Version,
        target: Version,
    },
    UpdateAvailable {
        current: Version,
        target: Version,
    },
    OlderTargetAvailable {
        current: Version,
        target: Version,
    },
    Updated {
        from: Version,
        to: Version,
        tag: String,
        install_path: PathBuf,
    },
    Reinstalled {
        version: Version,
        tag: String,
        install_path: PathBuf,
    },
}

impl UpdateOutcome {
    pub fn summary(&self) -> String {
        match self {
            Self::AlreadyUpToDate { current } => {
                format!("{BIN_NAME} is already up to date (v{current})")
            }
            Self::NewerThanRelease { current, target } => format!(
                "{BIN_NAME} v{current} is newer than release v{target} (use --force to install v{target})"
            ),
            Self::UpdateAvailable { current, target } => {
                format!(
                    "Update available: v{current} -> v{target}\nRun `{BIN_NAME} update` to install."
                )
            }
            Self::OlderTargetAvailable { current, target } => format!(
                "Target release v{target} is older than current v{current}\nRun `{BIN_NAME} update v{target}` to install."
            ),
            Self::Updated {
                from,
                to,
                install_path,
                ..
            } => format!(
                "Updated {BIN_NAME} from v{from} to v{to} ({})",
                install_path.display()
            ),
            Self::Reinstalled {
                version,
                install_path,
                ..
            } => format!(
                "Reinstalled {BIN_NAME} v{version} ({})",
                install_path.display()
            ),
        }
    }
}

#[derive(Debug, Deserialize)]
struct GithubRelease {
    tag_name: String,
    #[serde(default)]
    assets: Vec<GithubAsset>,
}

#[derive(Debug, Deserialize)]
struct GithubAsset {
    name: String,
    browser_download_url: String,
}

pub fn run(options: &UpdateOptions) -> Result<()> {
    let config = UpdateConfig::for_current_exe()?;
    let outcome = run_with_config(options, &config)?;
    println!("{}", outcome.summary());
    Ok(())
}

pub fn run_with_config(options: &UpdateOptions, config: &UpdateConfig) -> Result<UpdateOutcome> {
    let current = parse_version(&config.current_version)
        .with_context(|| format!("invalid current version: {}", config.current_version))?;
    let requested_tag = parse_requested_tag(options.version.as_deref())?;
    let explicit_target = requested_tag.is_some();

    let agent = build_agent(config)?;
    let release = fetch_release(&agent, config, requested_tag.as_deref())?;
    let target_version = parse_version(&release.tag_name)
        .with_context(|| format!("release tag {:?} is not a valid semver", release.tag_name))?;

    if options.check {
        return Ok(if target_version > current {
            UpdateOutcome::UpdateAvailable {
                current,
                target: target_version,
            }
        } else if target_version == current {
            UpdateOutcome::AlreadyUpToDate { current }
        } else if explicit_target {
            UpdateOutcome::OlderTargetAvailable {
                current,
                target: target_version,
            }
        } else {
            UpdateOutcome::NewerThanRelease {
                current,
                target: target_version,
            }
        });
    }

    if target_version == current && !options.force {
        return Ok(UpdateOutcome::AlreadyUpToDate { current });
    }
    if target_version < current && !explicit_target && !options.force {
        return Ok(UpdateOutcome::NewerThanRelease {
            current,
            target: target_version,
        });
    }

    let archive_name = config.target.archive_name(&release.tag_name);
    let (archive_url, checksum_url) = resolve_asset_urls(config, &release, &archive_name)?;

    eprintln!(
        "Downloading {BIN_NAME} {} ({})...",
        release.tag_name, config.target.triple
    );
    let checksums = fetch_text(&agent, &checksum_url, MAX_METADATA_BYTES, METADATA_TIMEOUT)
        .with_context(|| {
            format!(
                "failed to download {CHECKSUM_ASSET_NAME} for {}",
                release.tag_name
            )
        })?;
    let expected_sha256 = parse_sha256sums(&checksums, &archive_name).with_context(|| {
        format!("{CHECKSUM_ASSET_NAME} did not contain a valid SHA-256 entry for {archive_name}")
    })?;

    let archive_bytes = fetch_bytes(&agent, &archive_url, MAX_ARCHIVE_BYTES, DOWNLOAD_TIMEOUT)
        .with_context(|| format!("failed to download release archive {archive_name}"))?;
    verify_sha256(&archive_bytes, &expected_sha256, &archive_name)?;

    let binary_bytes = extract_binary(
        &archive_bytes,
        config.target.archive,
        config.target.binary_name,
    )?;
    replace_executable(&config.install_path, &binary_bytes)?;

    if target_version == current {
        Ok(UpdateOutcome::Reinstalled {
            version: target_version,
            tag: release.tag_name,
            install_path: config.install_path.clone(),
        })
    } else {
        Ok(UpdateOutcome::Updated {
            from: current,
            to: target_version,
            tag: release.tag_name,
            install_path: config.install_path.clone(),
        })
    }
}

fn build_agent(config: &UpdateConfig) -> Result<ureq::Agent> {
    let https_only =
        config.api_base.starts_with("https://") && config.download_base.starts_with("https://");
    #[allow(deprecated)]
    let crypto_provider = Arc::new(rustls::crypto::ring::default_provider());
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::Rustls)
        .root_certs(ureq::tls::RootCerts::WebPki)
        .unversioned_rustls_crypto_provider(crypto_provider)
        .build();
    let agent_config = ureq::Agent::config_builder()
        .tls_config(tls)
        .https_only(https_only)
        .timeout_connect(Some(Duration::from_secs(15)))
        .user_agent(format!("{BIN_NAME}/{}", config.current_version))
        .build();
    Ok(ureq::Agent::new_with_config(agent_config))
}

fn fetch_release(
    agent: &ureq::Agent,
    config: &UpdateConfig,
    requested_tag: Option<&str>,
) -> Result<GithubRelease> {
    let api_base = config.api_base.trim_end_matches('/');
    let url = match requested_tag {
        Some(tag) => format!("{api_base}/repos/{}/releases/tags/{tag}", config.repo),
        None => format!("{api_base}/repos/{}/releases/latest", config.repo),
    };

    let mut request = agent
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28");

    if config.api_base.starts_with("https://")
        && let Some(token) = github_token()
    {
        request = request.header("Authorization", &format!("Bearer {token}"));
    }

    let mut response = match request
        .config()
        .timeout_global(Some(METADATA_TIMEOUT))
        .build()
        .call()
    {
        Ok(response) => response,
        Err(ureq::Error::StatusCode(404)) => match requested_tag {
            Some(tag) => bail!("release {tag} was not found in {}", config.repo),
            None => bail!("no GitHub releases found for {}", config.repo),
        },
        Err(ureq::Error::StatusCode(403 | 429)) => bail!(
            "GitHub API request was rate-limited or forbidden while querying {}; \
             set GITHUB_TOKEN to authenticate",
            config.repo
        ),
        Err(err) => {
            return Err(err)
                .with_context(|| format!("failed to query release metadata from {url}"));
        }
    };

    let body = response
        .body_mut()
        .with_config()
        .limit(MAX_METADATA_BYTES)
        .read_to_string()
        .context("failed to read GitHub release metadata response")?;

    serde_json::from_str(&body).context("failed to parse GitHub release metadata JSON")
}

fn resolve_asset_urls(
    config: &UpdateConfig,
    release: &GithubRelease,
    archive_name: &str,
) -> Result<(String, String)> {
    if !release.assets.is_empty() {
        let archive_url = release
            .assets
            .iter()
            .find(|asset| asset.name == archive_name)
            .map(|asset| asset.browser_download_url.clone())
            .with_context(|| {
                format!(
                    "release {} does not contain an asset for {} (expected {archive_name})",
                    release.tag_name, config.target.triple
                )
            })?;
        let checksum_url = release
            .assets
            .iter()
            .find(|asset| asset.name == CHECKSUM_ASSET_NAME)
            .map(|asset| asset.browser_download_url.clone())
            .with_context(|| {
                format!(
                    "release {} is missing {CHECKSUM_ASSET_NAME}; refusing unverified install",
                    release.tag_name
                )
            })?;
        return Ok((archive_url, checksum_url));
    }

    let base = format!(
        "{}/{}/releases/download/{}",
        config.download_base.trim_end_matches('/'),
        config.repo,
        release.tag_name
    );
    Ok((
        format!("{base}/{archive_name}"),
        format!("{base}/{CHECKSUM_ASSET_NAME}"),
    ))
}

fn fetch_text(agent: &ureq::Agent, url: &str, max_bytes: u64, timeout: Duration) -> Result<String> {
    let mut response = agent
        .get(url)
        .config()
        .timeout_global(Some(timeout))
        .build()
        .call()
        .with_context(|| format!("HTTP GET {url} failed"))?;
    response
        .body_mut()
        .with_config()
        .limit(max_bytes)
        .read_to_string()
        .with_context(|| format!("failed reading response body from {url}"))
}

fn fetch_bytes(
    agent: &ureq::Agent,
    url: &str,
    max_bytes: u64,
    timeout: Duration,
) -> Result<Vec<u8>> {
    let mut response = agent
        .get(url)
        .config()
        .timeout_global(Some(timeout))
        .build()
        .call()
        .with_context(|| format!("HTTP GET {url} failed"))?;
    response
        .body_mut()
        .with_config()
        .limit(max_bytes)
        .read_to_vec()
        .with_context(|| format!("failed reading binary response body from {url}"))
}

fn github_token() -> Option<String> {
    std::env::var("GITHUB_TOKEN")
        .ok()
        .or_else(|| std::env::var("GH_TOKEN").ok())
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

pub fn parse_version(raw: &str) -> Result<Version> {
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    Version::parse(stripped).with_context(|| format!("invalid semantic version: {raw:?}"))
}

pub fn parse_requested_tag(raw: Option<&str>) -> Result<Option<String>> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        bail!("release version cannot be empty");
    }
    if trimmed.eq_ignore_ascii_case("latest") {
        return Ok(None);
    }
    let version = parse_version(trimmed).with_context(|| {
        format!("invalid target version {trimmed:?} (expected semver like 0.9.1 or v0.9.1)")
    })?;
    Ok(Some(format!("v{version}")))
}

pub fn parse_sha256sums(contents: &str, archive_name: &str) -> Option<String> {
    for line in contents.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.splitn(2, char::is_whitespace);
        let hash = parts.next()?.trim();
        let filename = parts
            .next()?
            .trim()
            .trim_start_matches('*')
            .trim_start_matches("./");
        if filename == archive_name
            && hash.len() == 64
            && hash.bytes().all(|byte| byte.is_ascii_hexdigit())
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

fn verify_sha256(bytes: &[u8], expected_hex: &str, archive_name: &str) -> Result<()> {
    let actual = sha256_hex(bytes);
    if actual != expected_hex.to_ascii_lowercase() {
        bail!(
            "checksum verification failed for {archive_name}: expected {expected_hex}, got {actual}"
        );
    }
    Ok(())
}

pub fn extract_binary(
    archive_bytes: &[u8],
    format: ArchiveFormat,
    binary_name: &str,
) -> Result<Vec<u8>> {
    match format {
        ArchiveFormat::TarGz => extract_tar_gz_binary(archive_bytes, binary_name),
        ArchiveFormat::Zip => extract_zip_binary(archive_bytes, binary_name),
    }
}

fn extract_tar_gz_binary(archive_bytes: &[u8], binary_name: &str) -> Result<Vec<u8>> {
    let decoder = GzDecoder::new(Cursor::new(archive_bytes));
    let mut archive = tar::Archive::new(decoder);
    let entries = archive
        .entries()
        .context("failed to read entries from tar.gz archive")?;

    for entry in entries {
        let entry = entry.context("failed to read tar.gz entry")?;
        if !entry.header().entry_type().is_file() {
            continue;
        }
        let path = entry.path().context("invalid path in tar.gz archive")?;
        if !is_matching_root_entry(&path, binary_name) {
            continue;
        }
        return read_bounded_binary(entry, binary_name);
    }

    bail!("release archive did not contain executable {binary_name}")
}

fn extract_zip_binary(archive_bytes: &[u8], binary_name: &str) -> Result<Vec<u8>> {
    let mut archive = zip::ZipArchive::new(Cursor::new(archive_bytes))
        .context("failed to open zip release archive")?;

    for index in 0..archive.len() {
        let file = archive
            .by_index(index)
            .with_context(|| format!("failed to read zip entry at index {index}"))?;
        if !file.is_file() {
            continue;
        }
        let Some(path) = file.enclosed_name() else {
            continue;
        };
        if !is_matching_root_entry(&path, binary_name) {
            continue;
        }
        return read_bounded_binary(file, binary_name);
    }

    bail!("release archive did not contain executable {binary_name}")
}

fn is_matching_root_entry(path: &Path, expected_name: &str) -> bool {
    let mut normal_components = path
        .components()
        .filter(|c| !matches!(c, Component::CurDir));
    matches!(
        (normal_components.next(), normal_components.next()),
        (Some(Component::Normal(name)), None) if name == expected_name
    )
}

fn read_bounded_binary<R: Read>(reader: R, binary_name: &str) -> Result<Vec<u8>> {
    let mut buf = Vec::new();
    reader
        .take(MAX_BINARY_BYTES + 1)
        .read_to_end(&mut buf)
        .with_context(|| format!("failed to extract {binary_name} from release archive"))?;
    if buf.len() as u64 > MAX_BINARY_BYTES {
        bail!(
            "extracted binary {binary_name} exceeded maximum allowed size ({MAX_BINARY_BYTES} bytes)"
        );
    }
    if buf.is_empty() {
        bail!("extracted binary {binary_name} is empty");
    }
    Ok(buf)
}

fn replace_executable(install_path: &Path, binary_bytes: &[u8]) -> Result<()> {
    let install_dir = install_path.parent().with_context(|| {
        format!(
            "cannot determine parent directory for {}",
            install_path.display()
        )
    })?;
    if !install_dir.exists() {
        bail!(
            "installation directory does not exist: {}",
            install_dir.display()
        );
    }

    let mut staged = Builder::new()
        .prefix(".token-usage-update-")
        .tempfile_in(install_dir)
        .map_err(|err| {
            if err.kind() == ErrorKind::PermissionDenied {
                anyhow::anyhow!(
                    "cannot write to {} (permission denied; rerun with elevated permissions or update manually)",
                    install_dir.display()
                )
            } else {
                anyhow::Error::new(err).context(format!(
                    "failed to create temporary update file in {}",
                    install_dir.display()
                ))
            }
        })?;

    staged
        .write_all(binary_bytes)
        .context("failed to write extracted binary to staging file")?;
    staged
        .as_file()
        .sync_all()
        .context("failed to sync staged binary to disk")?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        let mode = fs::metadata(install_path)
            .map(|metadata| metadata.permissions().mode() | 0o100)
            .unwrap_or(0o755);
        fs::set_permissions(staged.path(), fs::Permissions::from_mode(mode))
            .context("failed to set executable permissions on staged binary")?;

        staged.persist(install_path).map_err(|err| {
            if err.error.kind() == ErrorKind::PermissionDenied {
                anyhow::anyhow!(
                    "cannot replace {} (permission denied; rerun with elevated permissions or update manually)",
                    install_path.display()
                )
            } else {
                anyhow::Error::new(err.error).context(format!(
                    "failed to replace executable at {}",
                    install_path.display()
                ))
            }
        })?;
    }

    #[cfg(windows)]
    {
        let backup_name = format!(
            "{}.old",
            install_path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("token-usage.exe")
        );
        let backup_path = install_dir.join(backup_name);
        if backup_path.exists() {
            let _ = fs::remove_file(&backup_path);
        }

        let moved_existing = if install_path.exists() {
            fs::rename(install_path, &backup_path).with_context(|| {
                format!(
                    "failed to move current executable {} aside before replacing",
                    install_path.display()
                )
            })?;
            true
        } else {
            false
        };

        if let Err(err) = staged.persist(install_path) {
            if moved_existing {
                let _ = fs::rename(&backup_path, install_path);
            }
            return Err(anyhow::Error::new(err.error).context(format!(
                "failed to replace executable at {}",
                install_path.display()
            )));
        }

        if moved_existing {
            let _ = fs::remove_file(&backup_path);
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_target_matches_release_matrix() {
        assert_eq!(
            detect_target("linux", "x86_64").unwrap(),
            TargetSpec {
                triple: "x86_64-unknown-linux-gnu",
                archive: ArchiveFormat::TarGz,
                binary_name: "token-usage",
            }
        );
        assert_eq!(
            detect_target("linux", "aarch64").unwrap(),
            TargetSpec {
                triple: "aarch64-unknown-linux-gnu",
                archive: ArchiveFormat::TarGz,
                binary_name: "token-usage",
            }
        );
        assert_eq!(
            detect_target("macos", "aarch64").unwrap(),
            TargetSpec {
                triple: "aarch64-apple-darwin",
                archive: ArchiveFormat::TarGz,
                binary_name: "token-usage",
            }
        );
        assert_eq!(
            detect_target("macos", "x86_64").unwrap(),
            TargetSpec {
                triple: "x86_64-apple-darwin",
                archive: ArchiveFormat::TarGz,
                binary_name: "token-usage",
            }
        );
        assert_eq!(
            detect_target("windows", "x86_64").unwrap(),
            TargetSpec {
                triple: "x86_64-pc-windows-msvc",
                archive: ArchiveFormat::Zip,
                binary_name: "token-usage.exe",
            }
        );
        assert!(detect_target("freebsd", "x86_64").is_err());
    }

    #[test]
    fn parse_requested_tag_normalizes_and_rejects_invalid_inputs() {
        assert_eq!(parse_requested_tag(None).unwrap(), None);
        assert_eq!(parse_requested_tag(Some("latest")).unwrap(), None);
        assert_eq!(parse_requested_tag(Some("LATEST")).unwrap(), None);
        assert_eq!(
            parse_requested_tag(Some("0.9.2")).unwrap().as_deref(),
            Some("v0.9.2")
        );
        assert_eq!(
            parse_requested_tag(Some("v0.9.2")).unwrap().as_deref(),
            Some("v0.9.2")
        );
        assert_eq!(
            parse_requested_tag(Some("V1.0.0-rc.1")).unwrap().as_deref(),
            Some("v1.0.0-rc.1")
        );
        assert!(parse_requested_tag(Some("")).is_err());
        assert!(parse_requested_tag(Some("../v0.9.1")).is_err());
        assert!(parse_requested_tag(Some("v0.9.1?foo=bar")).is_err());
        assert!(parse_requested_tag(Some("not-a-version")).is_err());
    }

    #[test]
    fn parse_sha256sums_handles_gnu_binary_and_dot_slash_formats() {
        let hash = "a".repeat(64);
        let other = "b".repeat(64);
        let sums = format!(
            "# comment\n{other}  token-usage-v0.9.2-x86_64-apple-darwin.tar.gz\n{hash}  ./token-usage-v0.9.2-x86_64-unknown-linux-gnu.tar.gz\n"
        );
        assert_eq!(
            parse_sha256sums(&sums, "token-usage-v0.9.2-x86_64-unknown-linux-gnu.tar.gz"),
            Some(hash.clone())
        );

        let star_sums = format!(
            "{} *token-usage-v0.9.2-x86_64-pc-windows-msvc.zip\n",
            hash.to_uppercase()
        );
        assert_eq!(
            parse_sha256sums(&star_sums, "token-usage-v0.9.2-x86_64-pc-windows-msvc.zip"),
            Some(hash)
        );
        assert_eq!(
            parse_sha256sums("short  file.tar.gz\n", "file.tar.gz"),
            None
        );
    }

    #[test]
    fn is_matching_root_entry_accepts_only_root_binary() {
        assert!(is_matching_root_entry(
            Path::new("token-usage"),
            "token-usage"
        ));
        assert!(is_matching_root_entry(
            Path::new("./token-usage"),
            "token-usage"
        ));
        assert!(!is_matching_root_entry(
            Path::new("nested/token-usage"),
            "token-usage"
        ));
        assert!(!is_matching_root_entry(
            Path::new("../token-usage"),
            "token-usage"
        ));
        assert!(!is_matching_root_entry(
            Path::new("/token-usage"),
            "token-usage"
        ));
        assert!(!is_matching_root_entry(
            Path::new("README.md"),
            "token-usage"
        ));
    }
}
