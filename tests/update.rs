use flate2::{Compression, write::GzEncoder};
use std::{
    collections::HashMap,
    fs,
    io::{Read, Write},
    net::TcpListener,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
    time::Duration,
};
use tempfile::tempdir;
use token_usage::update::{
    ArchiveFormat, TargetSpec, UpdateConfig, UpdateOptions, UpdateOutcome, run_with_config,
    sha256_hex,
};

struct MockResponse {
    status: &'static str,
    content_type: &'static str,
    body: Vec<u8>,
}

struct MockServer {
    base_url: String,
    hits: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl MockServer {
    fn start(routes: HashMap<String, MockResponse>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();

        let routes = Arc::new(routes);
        let hits = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let hits_clone = Arc::clone(&hits);
        let stop_clone = Arc::clone(&stop);

        let handle = thread::spawn(move || {
            while !stop_clone.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                        let mut buf = [0u8; 4096];
                        let n = stream.read(&mut buf).unwrap_or(0);
                        if n == 0 {
                            continue;
                        }
                        hits_clone.fetch_add(1, Ordering::Relaxed);
                        let req = String::from_utf8_lossy(&buf[..n]);
                        let path = req
                            .lines()
                            .next()
                            .and_then(|line| line.split_whitespace().nth(1))
                            .unwrap_or("/");

                        let response = routes.get(path);
                        let (status, content_type, body) = match response {
                            Some(resp) => (resp.status, resp.content_type, resp.body.as_slice()),
                            None => ("404 Not Found", "text/plain", b"not found".as_slice()),
                        };
                        let header = format!(
                            "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = stream.write_all(header.as_bytes());
                        let _ = stream.write_all(body);
                        let _ = stream.flush();
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });

        Self {
            base_url: format!("http://{addr}"),
            hits,
            stop,
            handle: Some(handle),
        }
    }

    fn hits(&self) -> usize {
        self.hits.load(Ordering::Relaxed)
    }
}

impl Drop for MockServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn build_tar_gz(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    {
        let mut tar = tar::Builder::new(&mut encoder);
        for (name, data) in entries {
            let mut header = tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_mode(0o755);
            header.set_cksum();
            tar.append_data(&mut header, *name, *data).unwrap();
        }
        tar.finish().unwrap();
    }
    encoder.finish().unwrap()
}

fn build_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut zip = zip::ZipWriter::new(&mut cursor);
        let options = zip::write::SimpleFileOptions::default();
        for (name, data) in entries {
            zip.start_file(*name, options).unwrap();
            zip.write_all(data).unwrap();
        }
        zip.finish().unwrap();
    }
    cursor.into_inner()
}

fn linux_target() -> TargetSpec {
    TargetSpec {
        triple: "x86_64-unknown-linux-gnu",
        archive: ArchiveFormat::TarGz,
        binary_name: "token-usage",
    }
}

fn windows_target() -> TargetSpec {
    TargetSpec {
        triple: "x86_64-pc-windows-msvc",
        archive: ArchiveFormat::Zip,
        binary_name: "token-usage.exe",
    }
}

fn release_json(tag: &str, base_url: &str, assets: &[&str]) -> Vec<u8> {
    let asset_values: Vec<_> = assets
        .iter()
        .map(|name| {
            serde_json::json!({
                "name": name,
                "browser_download_url": format!("{base_url}/download/{tag}/{name}")
            })
        })
        .collect();
    serde_json::to_vec(&serde_json::json!({
        "tag_name": tag,
        "assets": asset_values
    }))
    .unwrap()
}

#[test]
fn cli_update_help_lists_options() {
    assert_cmd::Command::cargo_bin("token-usage")
        .unwrap()
        .args(["update", "--help"])
        .assert()
        .success()
        .stdout(predicates::str::contains("--check"))
        .stdout(predicates::str::contains("--force"))
        .stdout(predicates::str::contains("[VERSION]"));
}

#[test]
fn update_downloads_verifies_and_replaces_tar_gz_binary() {
    let dir = tempdir().unwrap();
    let install_path = dir.path().join("token-usage");
    fs::write(&install_path, b"old-binary-v0.9.1").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&install_path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    let archive_name = "token-usage-v0.9.2-x86_64-unknown-linux-gnu.tar.gz";
    let new_binary = b"#!/bin/sh\necho token-usage 0.9.2\n";
    let archive_bytes = build_tar_gz(&[
        ("./README.md", b"# token-usage"),
        ("./token-usage", new_binary),
    ]);
    let checksums = format!("{}  {archive_name}\n", sha256_hex(&archive_bytes));

    let mut routes = HashMap::new();
    routes.insert(
        "/repos/jinzer0/token-usage/releases/latest".to_string(),
        MockResponse {
            status: "200 OK",
            content_type: "application/json",
            body: serde_json::to_vec(&serde_json::json!({
                "tag_name": "v0.9.2",
                "assets": []
            }))
            .unwrap(),
        },
    );
    routes.insert(
        format!("/jinzer0/token-usage/releases/download/v0.9.2/{archive_name}"),
        MockResponse {
            status: "200 OK",
            content_type: "application/gzip",
            body: archive_bytes,
        },
    );
    routes.insert(
        "/jinzer0/token-usage/releases/download/v0.9.2/SHA256SUMS".to_string(),
        MockResponse {
            status: "200 OK",
            content_type: "text/plain",
            body: checksums.into_bytes(),
        },
    );
    let server = MockServer::start(routes);

    let config = UpdateConfig {
        repo: "jinzer0/token-usage".into(),
        api_base: server.base_url.clone(),
        download_base: server.base_url.clone(),
        current_version: "0.9.1".into(),
        target: linux_target(),
        install_path: install_path.clone(),
    };

    let outcome = run_with_config(&UpdateOptions::default(), &config).unwrap();
    assert_eq!(
        outcome,
        UpdateOutcome::Updated {
            from: semver::Version::new(0, 9, 1),
            to: semver::Version::new(0, 9, 2),
            tag: "v0.9.2".into(),
            install_path: install_path.clone(),
        }
    );
    assert_eq!(fs::read(&install_path).unwrap(), new_binary);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&install_path).unwrap().permissions().mode() & 0o777,
            0o755
        );
    }
    // No leftover staging temp files
    let leftover: Vec<_> = fs::read_dir(dir.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(leftover, vec!["token-usage"]);
}

#[test]
fn update_downloads_verifies_and_replaces_zip_binary_from_asset_urls() {
    let dir = tempdir().unwrap();
    let install_path = dir.path().join("token-usage.exe");
    fs::write(&install_path, b"old-windows-binary").unwrap();

    let archive_name = "token-usage-v0.9.2-x86_64-pc-windows-msvc.zip";
    let new_binary = b"MZ-fake-pe-v0.9.2";
    let archive_bytes = build_zip(&[
        ("README.md", b"# token-usage"),
        ("token-usage.exe", new_binary),
    ]);
    let checksums = format!("{}  {archive_name}\n", sha256_hex(&archive_bytes));

    let download_server = MockServer::start(HashMap::from([
        (
            format!("/download/v0.9.2/{archive_name}"),
            MockResponse {
                status: "200 OK",
                content_type: "application/zip",
                body: archive_bytes,
            },
        ),
        (
            "/download/v0.9.2/SHA256SUMS".to_string(),
            MockResponse {
                status: "200 OK",
                content_type: "text/plain",
                body: checksums.into_bytes(),
            },
        ),
    ]));

    let api_server = MockServer::start(HashMap::from([(
        "/repos/jinzer0/token-usage/releases/latest".to_string(),
        MockResponse {
            status: "200 OK",
            content_type: "application/json",
            body: release_json(
                "v0.9.2",
                &download_server.base_url,
                &[archive_name, "SHA256SUMS"],
            ),
        },
    )]));

    let config = UpdateConfig {
        repo: "jinzer0/token-usage".into(),
        api_base: api_server.base_url.clone(),
        download_base: download_server.base_url.clone(),
        current_version: "0.9.1".into(),
        target: windows_target(),
        install_path: install_path.clone(),
    };

    let outcome = run_with_config(&UpdateOptions::default(), &config).unwrap();
    assert!(matches!(outcome, UpdateOutcome::Updated { .. }));
    assert_eq!(fs::read(&install_path).unwrap(), new_binary);
}

#[test]
fn update_check_and_up_to_date_skip_downloads_and_force_reinstalls() {
    let dir = tempdir().unwrap();
    let install_path = dir.path().join("token-usage");
    fs::write(&install_path, b"original-binary").unwrap();

    let archive_name = "token-usage-v0.9.2-x86_64-unknown-linux-gnu.tar.gz";
    let archive_bytes = build_tar_gz(&[("token-usage", b"reinstalled-binary")]);
    let checksums = format!("{}  {archive_name}\n", sha256_hex(&archive_bytes));

    let download_server = MockServer::start(HashMap::from([
        (
            format!("/download/v0.9.2/{archive_name}"),
            MockResponse {
                status: "200 OK",
                content_type: "application/gzip",
                body: archive_bytes,
            },
        ),
        (
            "/download/v0.9.2/SHA256SUMS".to_string(),
            MockResponse {
                status: "200 OK",
                content_type: "text/plain",
                body: checksums.into_bytes(),
            },
        ),
    ]));
    let api_server = MockServer::start(HashMap::from([(
        "/repos/jinzer0/token-usage/releases/latest".to_string(),
        MockResponse {
            status: "200 OK",
            content_type: "application/json",
            body: release_json(
                "v0.9.2",
                &download_server.base_url,
                &[archive_name, "SHA256SUMS"],
            ),
        },
    )]));

    // --check with newer release available does not download anything
    let mut config = UpdateConfig {
        repo: "jinzer0/token-usage".into(),
        api_base: api_server.base_url.clone(),
        download_base: download_server.base_url.clone(),
        current_version: "0.9.1".into(),
        target: linux_target(),
        install_path: install_path.clone(),
    };
    let outcome = run_with_config(
        &UpdateOptions {
            check: true,
            ..Default::default()
        },
        &config,
    )
    .unwrap();
    assert_eq!(
        outcome,
        UpdateOutcome::UpdateAvailable {
            current: semver::Version::new(0, 9, 1),
            target: semver::Version::new(0, 9, 2),
        }
    );
    assert_eq!(download_server.hits(), 0);
    assert_eq!(fs::read(&install_path).unwrap(), b"original-binary");

    // Already on latest without --force does not download
    config.current_version = "0.9.2".into();
    let outcome = run_with_config(&UpdateOptions::default(), &config).unwrap();
    assert_eq!(
        outcome,
        UpdateOutcome::AlreadyUpToDate {
            current: semver::Version::new(0, 9, 2),
        }
    );
    assert_eq!(download_server.hits(), 0);

    // Current version newer than latest release does not downgrade without --force
    config.current_version = "0.9.3".into();
    let outcome = run_with_config(&UpdateOptions::default(), &config).unwrap();
    assert_eq!(
        outcome,
        UpdateOutcome::NewerThanRelease {
            current: semver::Version::new(0, 9, 3),
            target: semver::Version::new(0, 9, 2),
        }
    );
    assert_eq!(download_server.hits(), 0);

    // --force reinstalls even when already on target version
    config.current_version = "0.9.2".into();
    let outcome = run_with_config(
        &UpdateOptions {
            force: true,
            ..Default::default()
        },
        &config,
    )
    .unwrap();
    assert_eq!(
        outcome,
        UpdateOutcome::Reinstalled {
            version: semver::Version::new(0, 9, 2),
            tag: "v0.9.2".into(),
            install_path: install_path.clone(),
        }
    );
    assert_eq!(fs::read(&install_path).unwrap(), b"reinstalled-binary");
}

#[test]
fn update_explicit_version_fetches_tag_endpoint_and_allows_downgrade() {
    let dir = tempdir().unwrap();
    let install_path = dir.path().join("token-usage");
    fs::write(&install_path, b"v0.9.2-binary").unwrap();

    let archive_name = "token-usage-v0.9.0-x86_64-unknown-linux-gnu.tar.gz";
    let archive_bytes = build_tar_gz(&[("token-usage", b"v0.9.0-binary")]);
    let checksums = format!("{}  {archive_name}\n", sha256_hex(&archive_bytes));

    let download_server = MockServer::start(HashMap::from([
        (
            format!("/download/v0.9.0/{archive_name}"),
            MockResponse {
                status: "200 OK",
                content_type: "application/gzip",
                body: archive_bytes,
            },
        ),
        (
            "/download/v0.9.0/SHA256SUMS".to_string(),
            MockResponse {
                status: "200 OK",
                content_type: "text/plain",
                body: checksums.into_bytes(),
            },
        ),
    ]));
    let api_server = MockServer::start(HashMap::from([(
        "/repos/jinzer0/token-usage/releases/tags/v0.9.0".to_string(),
        MockResponse {
            status: "200 OK",
            content_type: "application/json",
            body: release_json(
                "v0.9.0",
                &download_server.base_url,
                &[archive_name, "SHA256SUMS"],
            ),
        },
    )]));

    let config = UpdateConfig {
        repo: "jinzer0/token-usage".into(),
        api_base: api_server.base_url.clone(),
        download_base: download_server.base_url.clone(),
        current_version: "0.9.2".into(),
        target: linux_target(),
        install_path: install_path.clone(),
    };

    let check_outcome = run_with_config(
        &UpdateOptions {
            version: Some("0.9.0".into()),
            check: true,
            force: false,
        },
        &config,
    )
    .unwrap();
    assert_eq!(
        check_outcome,
        UpdateOutcome::OlderTargetAvailable {
            current: semver::Version::new(0, 9, 2),
            target: semver::Version::new(0, 9, 0),
        }
    );

    let outcome = run_with_config(
        &UpdateOptions {
            version: Some("0.9.0".into()),
            check: false,
            force: false,
        },
        &config,
    )
    .unwrap();
    assert_eq!(
        outcome,
        UpdateOutcome::Updated {
            from: semver::Version::new(0, 9, 2),
            to: semver::Version::new(0, 9, 0),
            tag: "v0.9.0".into(),
            install_path: install_path.clone(),
        }
    );
    assert_eq!(fs::read(&install_path).unwrap(), b"v0.9.0-binary");
}

#[test]
fn update_rejects_checksum_mismatch_without_touching_existing_binary() {
    let dir = tempdir().unwrap();
    let install_path = dir.path().join("token-usage");
    fs::write(&install_path, b"safe-existing-binary").unwrap();

    let archive_name = "token-usage-v0.9.2-x86_64-unknown-linux-gnu.tar.gz";
    let archive_bytes = build_tar_gz(&[("token-usage", b"tampered-binary")]);
    let wrong_checksum = format!("{}  {archive_name}\n", "0".repeat(64));

    let download_server = MockServer::start(HashMap::from([
        (
            format!("/download/v0.9.2/{archive_name}"),
            MockResponse {
                status: "200 OK",
                content_type: "application/gzip",
                body: archive_bytes,
            },
        ),
        (
            "/download/v0.9.2/SHA256SUMS".to_string(),
            MockResponse {
                status: "200 OK",
                content_type: "text/plain",
                body: wrong_checksum.into_bytes(),
            },
        ),
    ]));
    let api_server = MockServer::start(HashMap::from([(
        "/repos/jinzer0/token-usage/releases/latest".to_string(),
        MockResponse {
            status: "200 OK",
            content_type: "application/json",
            body: release_json(
                "v0.9.2",
                &download_server.base_url,
                &[archive_name, "SHA256SUMS"],
            ),
        },
    )]));

    let config = UpdateConfig {
        repo: "jinzer0/token-usage".into(),
        api_base: api_server.base_url.clone(),
        download_base: download_server.base_url.clone(),
        current_version: "0.9.1".into(),
        target: linux_target(),
        install_path: install_path.clone(),
    };

    let err = run_with_config(&UpdateOptions::default(), &config).unwrap_err();
    assert!(
        err.to_string().contains("checksum verification failed"),
        "unexpected error: {err:#}"
    );
    assert_eq!(fs::read(&install_path).unwrap(), b"safe-existing-binary");
}

#[test]
fn update_reports_missing_checksums_missing_asset_not_found_and_rate_limit() {
    let dir = tempdir().unwrap();
    let install_path = dir.path().join("token-usage");
    fs::write(&install_path, b"existing").unwrap();

    // Missing SHA256SUMS
    let archive_name = "token-usage-v0.9.2-x86_64-unknown-linux-gnu.tar.gz";
    let api_no_sums = MockServer::start(HashMap::from([(
        "/repos/jinzer0/token-usage/releases/latest".to_string(),
        MockResponse {
            status: "200 OK",
            content_type: "application/json",
            body: release_json("v0.9.2", "http://127.0.0.1:1", &[archive_name]),
        },
    )]));
    let config = UpdateConfig {
        repo: "jinzer0/token-usage".into(),
        api_base: api_no_sums.base_url.clone(),
        download_base: api_no_sums.base_url.clone(),
        current_version: "0.9.1".into(),
        target: linux_target(),
        install_path: install_path.clone(),
    };
    let err = run_with_config(&UpdateOptions::default(), &config).unwrap_err();
    assert!(err.to_string().contains("SHA256SUMS"));

    // Missing platform asset
    let api_wrong_target = MockServer::start(HashMap::from([(
        "/repos/jinzer0/token-usage/releases/latest".to_string(),
        MockResponse {
            status: "200 OK",
            content_type: "application/json",
            body: release_json(
                "v0.9.2",
                "http://127.0.0.1:1",
                &[
                    "token-usage-v0.9.2-aarch64-apple-darwin.tar.gz",
                    "SHA256SUMS",
                ],
            ),
        },
    )]));
    let config = UpdateConfig {
        api_base: api_wrong_target.base_url.clone(),
        download_base: api_wrong_target.base_url.clone(),
        ..config
    };
    let err = run_with_config(&UpdateOptions::default(), &config).unwrap_err();
    assert!(err.to_string().contains("x86_64-unknown-linux-gnu"));

    // 404 unknown tag
    let err = run_with_config(
        &UpdateOptions {
            version: Some("9.9.9".into()),
            ..Default::default()
        },
        &config,
    )
    .unwrap_err();
    assert!(err.to_string().contains("v9.9.9 was not found"));

    // 403 rate limit
    let api_rate_limited = MockServer::start(HashMap::from([(
        "/repos/jinzer0/token-usage/releases/latest".to_string(),
        MockResponse {
            status: "403 Forbidden",
            content_type: "application/json",
            body: b"{}".to_vec(),
        },
    )]));
    let config = UpdateConfig {
        api_base: api_rate_limited.base_url.clone(),
        download_base: api_rate_limited.base_url.clone(),
        ..config
    };
    let err = run_with_config(&UpdateOptions::default(), &config).unwrap_err();
    assert!(err.to_string().contains("GITHUB_TOKEN"));
}
