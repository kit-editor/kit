//! Read GitHub releases and prepare a verified, same-volume macOS app replacement.
//! All filesystem, network and subprocess work here belongs on the background executor.

use anyhow::{Context as _, Result, bail, ensure};
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{collections::HashSet, fs::{self, File}, io::{Read, Write}, path::{Path, PathBuf}, process::{Command, Stdio}, sync::atomic::{AtomicU64, Ordering}, time::Duration};
use tempfile::TempDir;

const REPO: &str = "https://api.github.com/repos/kit-editor/kit";
const MAX_JSON: u64 = 2 << 20;
const MAX_ASSET: u64 = 1 << 30;
const MAX_EXPANDED: u64 = 2 << 30;
const BUNDLE_ID: &str = "dev.kit-browser.Kit";
pub const RELEASES_PAGE: &str = "https://github.com/kit-editor/kit/releases";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: Version,
    asset_id: u64,
    pub size: u64,
    digest: String,
}

#[derive(Deserialize)]
struct GithubRelease {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<GithubAsset>,
}

#[derive(Deserialize)]
struct GithubAsset {
    id: u64,
    name: String,
    size: u64,
    digest: Option<String>,
    state: String,
}

fn asset_name() -> Result<&'static str> {
    match std::env::consts::ARCH {
        "aarch64" => Ok("Kit-macos-arm64.zip"),
        "x86_64" => Ok("Kit-macos-x86_64.zip"),
        _ => bail!("unsupported CPU architecture"),
    }
}

fn select_release(json: &[u8], current: &Version, wanted: &str) -> Result<Option<Release>> {
    let release: GithubRelease = serde_json::from_slice(json).context("invalid GitHub release metadata")?;
    if release.draft || release.prerelease { return Ok(None); }
    let version = Version::parse(release.tag_name.strip_prefix('v').context("invalid release tag")?)?;
    if !version.pre.is_empty() || version <= *current { return Ok(None); }
    let mut assets = release.assets.into_iter().filter(|asset| asset.name == wanted && asset.state == "uploaded");
    let asset = assets.next().context("no build for this CPU architecture")?;
    ensure!(assets.next().is_none(), "ambiguous release asset");
    ensure!(asset.id > 0 && (1..=MAX_ASSET).contains(&asset.size), "invalid release asset size or ID");
    let digest = asset.digest.as_deref().and_then(|d| d.strip_prefix("sha256:")).context("release asset has no SHA-256 digest")?;
    ensure!(digest.len() == 64 && digest.bytes().all(|c| c.is_ascii_hexdigit()), "invalid SHA-256 digest");
    Ok(Some(Release { version, asset_id: asset.id, size: asset.size, digest: digest.to_ascii_lowercase() }))
}

fn valid_token(token: &str) -> bool {
    !token.is_empty() && token.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.'))
}

/// If anonymous access is unavailable, use the user's existing GitHub credential helper, without
/// prompting or putting credentials in arguments, logs, settings, or the release URL.
fn credential() -> Option<String> {
    if let Ok(token) = std::env::var("KIT_UPDATE_TOKEN") {
        return valid_token(&token).then_some(token);
    }
    let mut child = Command::new("/usr/bin/git").arg("credential").arg("fill")
        .current_dir(std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/")))
        .env("GIT_TERMINAL_PROMPT", "0").env("GIT_ASKPASS", "/usr/bin/false")
        .env("GCM_INTERACTIVE", "never")
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    child.stdin.take()?.write_all(b"protocol=https\nhost=github.com\npath=kit-editor/kit.git\n\n").ok()?;
    let out = child.wait_with_output().ok()?;
    if !out.status.success() { return None; }
    let text = String::from_utf8(out.stdout).ok()?;
    text.lines().find_map(|line| line.strip_prefix("password=")).filter(|token| valid_token(token)).map(str::to_owned)
}

/// Use macOS's TLS stack via curl. `-q` ignores local curl configuration, and ordinary
/// `--location` (never --location-trusted) does not forward Authorization to another host.
/// The token, when required, is passed over stdin rather than as a process argument.
fn get(url: &str, token: Option<&str>, accept: &str, output: &Path, limit: u64, progress: Option<&AtomicU64>) -> Result<u16> {
    ensure!(url.starts_with(REPO) && url.as_bytes().get(REPO.len()).is_none_or(|&c| c == b'/'), "invalid release endpoint");
    let mut command = Command::new("/usr/bin/curl");
    command.args(["-q", "--silent", "--show-error", "--location", "--max-redirs", "4", "--proto", "=https", "--proto-redir", "=https",
        "--connect-timeout", "15", "--max-time", if progress.is_some() { "600" } else { "30" }, "--max-filesize", &limit.to_string(),
        "--user-agent", "Kit-Updater", "--header", &format!("Accept: {accept}"), "--header", "X-GitHub-Api-Version: 2022-11-28",
        "--output"]).arg(output).args(["--write-out", "%{http_code}"]);
    if token.is_some() { command.args(["--config", "-"]); }
    let mut child = command.arg(url).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().context("could not start HTTPS request")?;
    if let Some(token) = token {
        ensure!(valid_token(token), "invalid GitHub credential");
        let mut input = child.stdin.take().context("missing request input")?;
        writeln!(input, "header = \"Authorization: Bearer {token}\"")?;
    } else { drop(child.stdin.take()); }
    // No pipe carries the downloaded data; curl writes straight to the private temp file.
    loop {
        if let Ok(meta) = fs::metadata(output) {
            if meta.len() > limit {
                _ = child.kill(); _ = child.wait();
                bail!("release response exceeds the permitted size");
            }
            if let Some(progress) = progress { progress.store(meta.len(), Ordering::Relaxed); }
        }
        if child.try_wait()?.is_some() { break; }
        std::thread::sleep(Duration::from_millis(100));
    }
    let result = child.wait_with_output()?;
    ensure!(result.status.success(), "HTTPS request failed ({})", result.status);
    let status = String::from_utf8_lossy(&result.stdout).trim().parse::<u16>().context("missing HTTP response status")?;
    ensure!(fs::metadata(output)?.len() <= limit, "release response exceeds the permitted size");
    Ok(status)
}

const JSON: &str = "application/vnd.github+json";

/// Try public access first; fall back to the Git credential helper when necessary.
/// An accessible repository with no published releases is not an error.
pub fn check() -> Result<Option<Release>> {
    let current = Version::parse(env!("CARGO_PKG_VERSION"))?;
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("release.json");
    // Every release is a complete app bundle: upgrade directly to the latest
    // stable release, regardless of how many intermediate versions exist.
    let url = format!("{REPO}/releases/latest");
    let status = get(&url, None, JSON, &file, MAX_JSON, None)?;
    if status == 200 { return select_release(&fs::read(file)?, &current, asset_name()?); }
    if status == 404 || status == 401 || status == 403 {
        let token = credential();
        let status = if token.is_some() { get(&url, token.as_deref(), JSON, &file, MAX_JSON, None)? } else { status };
        if status == 200 { return select_release(&fs::read(file)?, &current, asset_name()?); }
        if status == 404 && get(REPO, token.as_deref(), JSON, &file, MAX_JSON, None)? == 200 { return Ok(None); }
        bail!("GitHub release access is required (HTTP {status})");
    }
    bail!("GitHub returned HTTP {status}")
}

#[cfg(target_os = "macos")]
fn team_id() -> Result<&'static str> {
    let team = option_env!("KIT_UPDATE_TEAM_ID").filter(|team| team.len() == 10 && team.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()));
    team.context("this build has no trusted update signing team; install the first signed release manually")
}

#[cfg(target_os = "macos")]
fn plist(bundle: &Path, key: &str) -> Result<String> {
    let out = Command::new("/usr/libexec/PlistBuddy").args(["-c", &format!("Print :{key}")]).arg(bundle.join("Contents/Info.plist")).output()?;
    ensure!(out.status.success(), "invalid application bundle metadata");
    Ok(String::from_utf8(out.stdout)?.trim().to_owned())
}

#[cfg(target_os = "macos")]
fn verify_signature(bundle: &Path, requirement: &str) -> Result<()> {
    // codesign treats a separate `-R` argument as a requirement *file*. The
    // equals form is required when supplying the actual requirement language.
    ensure!(Command::new("/usr/bin/codesign").args(["--verify", "--strict", "--deep", &format!("-R={requirement}")]).arg(bundle).stdout(Stdio::null()).stderr(Stdio::null()).status()?.success(), "release signature is not from Kit's trusted signing team");
    Ok(())
}

#[cfg(target_os = "macos")]
fn verify_bundle(bundle: &Path, version: &Version) -> Result<()> {
    ensure!(plist(bundle, "CFBundleIdentifier")? == BUNDLE_ID, "incorrect application identifier");
    ensure!(plist(bundle, "CFBundleShortVersionString")? == version.to_string(), "release version does not match app bundle");
    ensure!(plist(bundle, "CFBundleExecutable")? == "kit", "incorrect bundle executable");
    let team = team_id()?;
    let requirement = format!("anchor apple generic and identifier \"{BUNDLE_ID}\" and certificate leaf[field.1.2.840.113635.100.6.1.13] exists and certificate leaf[subject.OU] = \"{team}\"");
    verify_signature(bundle, &requirement)?;
    ensure!(Command::new("/usr/sbin/spctl").args(["--assess", "--type", "execute"]).arg(bundle).stdout(Stdio::null()).stderr(Stdio::null()).status()?.success(), "macOS rejected the release signature or notarization");
    Ok(())
}

fn verify_digest(path: &Path, release: &Release) -> Result<()> {
    let mut file = File::open(path)?;
    ensure!(file.metadata()?.len() == release.size, "downloaded asset size does not match GitHub");
    let mut hash = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 { break; }
        hash.update(&buffer[..read]);
    }
    ensure!(hash.finalize().iter().map(|byte| format!("{byte:02x}")).collect::<String>() == release.digest, "downloaded asset SHA-256 does not match GitHub");
    Ok(())
}

/// Validate every ZIP entry before ditto extracts it. No symlinks, escaping paths,
/// duplicate files or unreasonable expansion; ditto preserves the notarized bundle's
/// extended attributes. AppleDouble metadata from ditto is allowed under __MACOSX.
fn validate_archive(path: &Path) -> Result<()> {
    let mut archive = zip::ZipArchive::new(File::open(path)?)?;
    let mut seen = HashSet::new();
    let mut total = 0u64;
    let mut executable = false;
    ensure!(archive.len() <= 10_000, "release archive has too many entries");
    for index in 0..archive.len() {
        let entry = archive.by_index_raw(index)?;
        let name = entry.enclosed_name().context("unsafe release archive path")?;
        ensure!(name.starts_with("Kit.app") || name.starts_with("__MACOSX/Kit.app") || (entry.is_dir() && name == Path::new("__MACOSX")), "unexpected file in release archive");
        ensure!(name.components().all(|part| matches!(part, std::path::Component::Normal(_))), "unsafe release archive path");
        ensure!(seen.insert(name.to_string_lossy().to_lowercase()), "duplicate release archive path");
        if let Some(mode) = entry.unix_mode() {
            ensure!(matches!(mode & 0o170000, 0 | 0o100000 | 0o040000), "unexpected file type in release archive");
        }
        total = total.checked_add(entry.size()).context("release archive size overflow")?;
        ensure!(total <= MAX_EXPANDED, "release archive expands beyond its permitted size");
        executable |= name == Path::new("Kit.app/Contents/MacOS/kit");
    }
    ensure!(executable, "release archive has no Kit executable");
    Ok(())
}

/// A private temporary directory in the installation's parent, guaranteeing the eventual
/// replacement can use an atomic same-volume directory swap. Dropping it discards the update.
pub struct Staged {
    dir: TempDir,
    installed: PathBuf,
    version: Version,
}

#[cfg(target_os = "macos")]
pub fn download(release: &Release, progress: &AtomicU64) -> Result<Staged> {
    team_id()?;
    let installed = crate::launch::bundle_path().context("install Kit.app before using automatic updates")?;
    ensure!(installed.file_name().is_some_and(|name| name == "Kit.app") && plist(&installed, "CFBundleIdentifier")? == BUNDLE_ID, "cannot update this application bundle");
    let parent = installed.parent().context("missing application directory")?;
    let dir = tempfile::Builder::new().prefix(".kit-update-").tempdir_in(parent).context("Kit's application directory is not writable")?;
    let archive = dir.path().join("Kit.zip");
    let url = format!("{REPO}/releases/assets/{}", release.asset_id);
    let mut status = get(&url, None, "application/octet-stream", &archive, release.size, Some(progress))?;
    if matches!(status, 401 | 403 | 404) {
        let token = credential().context("GitHub release access is required")?;
        progress.store(0, Ordering::Relaxed);
        status = get(&url, Some(&token), "application/octet-stream", &archive, release.size, Some(progress))?;
    }
    ensure!(status == 200, "GitHub asset download returned HTTP {status}");
    verify_digest(&archive, release)?;
    validate_archive(&archive)?;
    ensure!(Command::new("/usr/bin/ditto").args(["-x", "-k"]).arg(&archive).arg(dir.path()).status()?.success(), "could not unpack release archive");
    verify_bundle(&dir.path().join("Kit.app"), &release.version)?;
    fs::remove_file(archive)?;
    progress.store(release.size, Ordering::Relaxed);
    Ok(Staged { dir, installed, version: release.version.clone() })
}

#[cfg(not(target_os = "macos"))]
pub fn download(_: &Release, _: &AtomicU64) -> Result<Staged> { bail!("automatic updates are supported on macOS") }

#[cfg(target_os = "macos")]
fn swap(left: &Path, right: &Path) -> Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let left = CString::new(left.as_os_str().as_bytes())?;
    let right = CString::new(right.as_os_str().as_bytes())?;
    // SAFETY: both are valid NUL-terminated paths, alive through the call. RENAME_SWAP
    // exchanges existing directories atomically, or returns an error without changing them.
    let result = unsafe { libc::renameatx_np(libc::AT_FDCWD, left.as_ptr(), libc::AT_FDCWD, right.as_ptr(), libc::RENAME_SWAP) };
    if result == 0 { Ok(()) } else { Err(std::io::Error::last_os_error().into()) }
}

/// Replace the app only after the user elects to restart. The old app stays in the
/// staging directory until LaunchServices accepts the relaunch. User data is untouched.
#[cfg(target_os = "macos")]
pub fn install(staged: Staged, project: Option<PathBuf>) -> Result<()> {
    let replacement = staged.dir.path().join("Kit.app");
    verify_bundle(&replacement, &staged.version)?;
    ensure!(crate::launch::bundle_path().as_ref() == Some(&staged.installed), "Kit installation moved during the update");
    ensure!(plist(&staged.installed, "CFBundleShortVersionString")? == env!("CARGO_PKG_VERSION"), "Kit installation changed during the update");
    swap(&replacement, &staged.installed).context("could not atomically replace Kit.app")?;
    // Wait for the current process (including its Unix socket cleanup) to exit before
    // relaunching. If LaunchServices fails, do not delete the last working bundle.
    const RELAUNCH: &str = r#"
        remaining=120
        while kill -0 "$1" 2>/dev/null; do
            [ "$remaining" -gt 0 ] || exit 1
            remaining=$((remaining - 1))
            sleep 1
        done
        if [ -n "$4" ]; then
            /usr/bin/open -n "$2" --args "$4" || exit 1
        else
            /usr/bin/open -n "$2" || exit 1
        fi
        /bin/rm -rf "$3"
    "#;
    let restart = Command::new("/bin/sh").args(["-c", RELAUNCH, "kit-restart", &std::process::id().to_string()])
        .arg(&staged.installed).arg(staged.dir.path()).arg(project.unwrap_or_default())
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    if let Err(error) = restart {
        if let Err(rollback) = swap(&replacement, &staged.installed) {
            let backup = staged.dir.keep();
            bail!("could not relaunch or roll back Kit ({error}; {rollback}); previous bundle retained at {}", backup.display());
        }
        return Err(error).context("could not launch update restart helper; Kit was restored");
    }
    // The restart helper owns cleanup now; otherwise TempDir would delete the old app
    // while the current process is still running from it.
    _ = staged.dir.keep();
    Ok(())
}

#[cfg(not(target_os = "macos"))]
pub fn install(_: Staged, _: Option<PathBuf>) -> Result<()> { bail!("automatic updates are supported on macOS") }

#[cfg(test)]
pub fn test_release() -> Release {
    Release { version: Version::new(1, 2, 3), asset_id: 123, size: 100, digest: "a".repeat(64) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn metadata() -> serde_json::Value {
        json!({"tag_name":"v1.2.3", "draft":false, "prerelease":false, "assets":[
            {"id":123,"name":"Kit-macos-arm64.zip","size":100,"state":"uploaded","digest":format!("sha256:{}", "a".repeat(64))},
            {"id":124,"name":"Kit-macos-x86_64.zip","size":150,"state":"uploaded","digest":format!("sha256:{}", "b".repeat(64))}
        ]})
    }

    #[test]
    fn selects_only_new_stable_releases_with_the_correct_architecture_and_digest() {
        let mut metadata = metadata();
        let select = |meta: &serde_json::Value, version| select_release(&serde_json::to_vec(meta).unwrap(), &version, "Kit-macos-arm64.zip");
        assert_eq!(select(&metadata, Version::new(1, 2, 2)).unwrap(), Some(test_release()));
        assert_eq!(select(&metadata, Version::new(1, 2, 3)).unwrap(), None);
        assert_eq!(select(&metadata, Version::new(2, 0, 0)).unwrap(), None);
        metadata["prerelease"] = json!(true);
        assert_eq!(select(&metadata, Version::new(1, 0, 0)).unwrap(), None);
        metadata["prerelease"] = json!(false);
        metadata["assets"][0]["digest"] = json!(null);
        assert!(select(&metadata, Version::new(1, 0, 0)).is_err());
        metadata["assets"][0]["name"] = json!("Kit-macos-other.zip");
        assert!(select(&metadata, Version::new(1, 0, 0)).is_err());
    }

    #[test]
    fn upgrades_directly_to_the_latest_release_across_version_gaps() {
        let mut latest = metadata();
        latest["tag_name"] = json!("v0.1.4");
        let json = serde_json::to_vec(&latest).unwrap();
        for patch in [2, 3] {
            let release = select_release(&json, &Version::new(0, 1, patch), "Kit-macos-arm64.zip").unwrap().unwrap();
            assert_eq!(release.version, Version::new(0, 1, 4));
        }
    }

    #[test]
    fn rejects_incomplete_or_tampered_downloads_before_unpacking() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Kit.zip");
        fs::write(&file, b"abc").unwrap();
        let mut release = test_release();
        release.size = 3;
        release.digest = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".into();
        verify_digest(&file, &release).unwrap();
        fs::write(&file, b"xyz").unwrap();
        assert!(verify_digest(&file, &release).is_err());
        fs::write(&file, b"ab").unwrap();
        assert!(verify_digest(&file, &release).is_err());
    }

    #[test]
    fn rejects_archive_paths_outside_the_app_and_symlinks() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Kit.zip");
        for name in ["Kit.app/Contents/MacOS/kit", "../outside", "Kit.app/../../outside", "/absolute"] {
            let mut zip = zip::ZipWriter::new(File::create(&path).unwrap());
            zip.start_file("Kit.app/Contents/Info.plist", zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(b"fixture").unwrap();
            zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(b"fixture").unwrap();
            zip.finish().unwrap();
            assert_eq!(validate_archive(&path).is_ok(), name.starts_with("Kit.app/Contents/"), "{name}");
        }
        let mut zip = zip::ZipWriter::new(File::create(&path).unwrap());
        zip.start_file("Kit.app/Contents/MacOS/kit", zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(b"fixture").unwrap();
        zip.add_symlink("Kit.app/escape", "../../outside", zip::write::SimpleFileOptions::default()).unwrap();
        zip.finish().unwrap();
        assert!(validate_archive(&path).is_err());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn codesign_verifies_an_inline_requirement_and_rejects_a_wrong_identity() {
        let dir = tempfile::tempdir().unwrap();
        let executable = dir.path().join("kit-test");
        fs::copy("/usr/bin/true", &executable).unwrap();
        assert!(Command::new("/usr/bin/codesign").args(["--force", "--sign", "-", "--identifier", BUNDLE_ID]).arg(&executable).output().unwrap().status.success());
        verify_signature(&executable, &format!("identifier \"{BUNDLE_ID}\"")).unwrap();
        assert!(verify_signature(&executable, "identifier \"invalid.example\"").is_err());
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "requires a genuine signed archive and a trusted Apple team build"]
    fn validates_a_real_signed_release_archive() {
        let archive = PathBuf::from(std::env::var_os("KIT_TEST_SIGNED_ARCHIVE").expect("signed release ZIP path"));
        validate_archive(&archive).unwrap();
        let dir = tempfile::tempdir().unwrap();
        assert!(Command::new("/usr/bin/ditto").args(["-x", "-k"]).arg(&archive).arg(dir.path()).status().unwrap().success());
        let bundle = dir.path().join("Kit.app");
        let version = Version::parse(&plist(&bundle, "CFBundleShortVersionString").unwrap()).unwrap();
        verify_bundle(&bundle, &version).unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn actual_ditto_archive_and_atomic_replacement_of_scratch_bundles() {
        let dir = tempfile::tempdir().unwrap();
        let previous = dir.path().join("previous/Kit.app");
        let new = dir.path().join("new/Kit.app");
        for (bundle, value) in [(&previous, b"old"), (&new, b"new")] {
            let executable = bundle.join("Contents/MacOS/kit");
            fs::create_dir_all(executable.parent().unwrap()).unwrap();
            fs::write(executable, value).unwrap();
        }
        let archive = dir.path().join("Kit.zip");
        assert!(Command::new("/usr/bin/ditto").args(["-c", "-k", "--keepParent"]).arg(&new).arg(&archive).status().unwrap().success());
        validate_archive(&archive).unwrap();
        swap(&previous, &new).unwrap();
        assert_eq!(fs::read(previous.join("Contents/MacOS/kit")).unwrap(), b"new");
        assert_eq!(fs::read(new.join("Contents/MacOS/kit")).unwrap(), b"old");
        swap(&previous, &new).unwrap();
        assert_eq!(fs::read(previous.join("Contents/MacOS/kit")).unwrap(), b"old");
    }

    #[test]
    #[ignore = "requires real read-only GitHub credentials"]
    fn live_github_release_check() {
        let result = check().expect("release access");
        eprintln!("Latest eligible release: {:?}", result.map(|r| r.version));
    }
}
