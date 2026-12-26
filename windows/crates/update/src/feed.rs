use crate::{checked_version, installed_location, MAINTENANCE};
use minisign_verify::{PublicKey, Signature};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::io::{self, Read, Write};
use url::Url;

const MAX_FEED: u64 = 128 * 1024;
pub(crate) const MAX_PACKAGE: u64 = 512 * 1024 * 1024;

pub struct Config {
    feed: Url,
    key: PublicKey,
    #[cfg(feature = "windows-probe")]
    ca: Option<std::path::PathBuf>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    payload: String,
    signature: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    schema: u32,
    product: String,
    channel: String,
    arch: String,
    package: String,
    version: String,
    url: String,
    size: u64,
    sha256: String,
    signature: String,
    notes: String,
}

/// Ein geprüftes Angebot, dessen Felder der Aufrufer nicht verändern kann.
pub struct Offer {
    manifest: Manifest,
    url: Url,
    identity: String,
}

impl Offer {
    pub fn version(&self) -> &str {
        &self.manifest.version
    }

    pub fn notes(&self) -> &str {
        &self.manifest.notes
    }

    pub fn identity(&self) -> &str {
        &self.identity
    }

    pub fn size(&self) -> u64 {
        self.manifest.size
    }
}

impl Config {
    pub fn embedded() -> Result<Option<Self>, String> {
        match (
            option_env!("HBK_UPDATE_FEED"),
            option_env!("HBK_UPDATE_PUBLIC_KEY"),
        ) {
            (None, None) => Ok(None),
            (Some(feed), Some(key)) => Self::new(feed, key).map(Some),
            _ => Err("Der private Updatekanal ist unvollständig konfiguriert.".into()),
        }
    }

    pub fn new(feed: &str, key: &str) -> Result<Self, String> {
        Ok(Self {
            feed: https_url(feed)?,
            key: PublicKey::from_base64(key).map_err(|error| error.to_string())?,
            #[cfg(feature = "windows-probe")]
            ca: None,
        })
    }

    #[cfg(feature = "windows-probe")]
    pub fn loopback_probe(feed: &str, key: &str, ca: std::path::PathBuf) -> Result<Self, String> {
        let mut config = Self::new(feed, key)?;
        if config.feed.host_str() != Some("127.0.0.1") {
            return Err("Die Proben-CA ist auf 127.0.0.1 beschränkt.".into());
        }
        config.ca = Some(ca);
        Ok(config)
    }

    fn ca(&self) -> Option<&std::path::Path> {
        #[cfg(feature = "windows-probe")]
        return self.ca.as_deref();
        #[cfg(not(feature = "windows-probe"))]
        None
    }

    pub fn check(&self, current_version: &str) -> Result<Option<Offer>, String> {
        let mut bytes = Vec::new();
        fetch(&self.feed, MAX_FEED, &mut bytes, self.ca())?;
        self.verify_feed(&bytes, current_version)
    }

    pub fn verify_feed(
        &self,
        bytes: &[u8],
        current_version: &str,
    ) -> Result<Option<Offer>, String> {
        if bytes.len() as u64 > MAX_FEED {
            return Err("Update-Manifest ist zu groß.".into());
        }
        let envelope: Envelope =
            serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
        let signature = parse_signature(&envelope.signature)?;
        self.key
            .verify(envelope.payload.as_bytes(), &signature, false)
            .map_err(|error| format!("Ungültige Manifestsignatur: {error}"))?;
        let manifest: Manifest =
            serde_json::from_str(&envelope.payload).map_err(|error| error.to_string())?;
        let version = checked_version(&manifest.version)?;
        if manifest.schema != 1
            || manifest.product != "hoerbuchkloeppler"
            || manifest.channel != "private-test"
            || manifest.arch != "x86_64"
            || manifest.package != "zip"
            || !(1..=MAX_PACKAGE).contains(&manifest.size)
            || manifest.sha256.len() != 64
            || !manifest
                .sha256
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
            || manifest.notes.len() > 16 * 1024
        {
            return Err("Das Update-Manifest passt nicht zu diesem Programm.".into());
        }
        let url = https_url(&manifest.url)?;
        let expected = self
            .feed
            .join(&format!("Hoerbuchkloeppler-{version}-x64.zip"))
            .map_err(|error| error.to_string())?;
        if url != expected {
            return Err("Die Paketadresse liegt außerhalb des privaten Updatekanals.".into());
        }
        if version <= checked_version(current_version)? {
            return Ok(None);
        }
        Ok(Some(Offer {
            manifest,
            url,
            identity: format!("{:x}", Sha256::digest(envelope.payload.as_bytes())),
        }))
    }

    pub fn verify_package(&self, offer: &Offer, mut input: impl Read) -> Result<(), String> {
        let signature = parse_signature(&offer.manifest.signature)?;
        let mut verifier = self
            .key
            .verify_stream(&signature)
            .map_err(|error| error.to_string())?;
        let mut hash = Sha256::new();
        let mut total = 0;
        let mut buffer = [0; 65536];
        loop {
            let count = input.read(&mut buffer).map_err(|error| error.to_string())?;
            if count == 0 {
                break;
            }
            total += count as u64;
            if total > offer.size() {
                return Err("Updatepaket ist größer als angekündigt.".into());
            }
            hash.update(&buffer[..count]);
            verifier.update(&buffer[..count]);
        }
        if total != offer.size() || format!("{:x}", hash.finalize()) != offer.manifest.sha256 {
            return Err("Größe oder SHA-256 des Updatepakets stimmt nicht.".into());
        }
        verifier
            .finalize()
            .map_err(|error| format!("Ungültige Paketsignatur: {error}"))
    }

    pub(crate) fn download(&self, offer: &Offer, output: impl Write) -> Result<(), String> {
        fetch(&offer.url, offer.size(), output, self.ca())
    }

    /// Die Oberfläche muss vorher alle Fenster prüfen und neue Arbeit sperren.
    /// Der Helfer lädt und prüft das Angebot nochmals, bevor er umschaltet.
    pub fn handoff(&self, offer: &Offer) -> Result<(), String> {
        let exe = std::env::current_exe().map_err(|error| error.to_string())?;
        let (root, current) = installed_location(&exe)
            .ok_or("Das Programm wurde nicht über den Windows-Installer installiert.")?;
        crate::install::check_cli_idle(exe.parent().ok_or("Programmordner fehlt.")?)?;
        std::process::Command::new(root.join(MAINTENANCE))
            .args(["update", current, offer.version(), offer.identity()])
            .spawn()
            .map_err(|error| format!("Update-Helfer konnte nicht gestartet werden: {error}"))?;
        Ok(())
    }
}

fn parse_signature(text: &str) -> Result<Signature, String> {
    Signature::decode(text).map_err(|error| error.to_string())
}

fn https_url(value: &str) -> Result<Url, String> {
    let url = Url::parse(value).map_err(|_| "Ungültige Updateadresse.")?;
    if url.scheme() != "https"
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.path().contains('%')
    {
        return Err("Die Updateadresse muss HTTPS ohne Zugangsdaten verwenden.".into());
    }
    Ok(url)
}

fn fetch(
    url: &Url,
    limit: u64,
    mut output: impl Write,
    ca: Option<&std::path::Path>,
) -> Result<(), String> {
    use std::process::{Command, Stdio};
    // Keine Benutzerkonfiguration, keine Weiterleitungen und nur HTTPS.
    let mut command = Command::new(system_curl()?);
    crate::background(&mut command);
    command.arg("-q");
    if let Some(ca) = ca {
        command.args(["--noproxy", "127.0.0.1", "--cacert"]).arg(ca);
    }
    let mut child = command
        .args([
            "--globoff",
            "--fail",
            "--silent",
            "--proto",
            "=https",
            "--connect-timeout",
            "10",
            "--max-time",
            "180",
            "--max-filesize",
        ])
        .arg(limit.to_string())
        .arg("--url")
        .arg(url.as_str())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("HTTPS-Download konnte nicht gestartet werden: {error}"))?;
    let stdout = child.stdout.take().ok_or("Download-Ausgabe fehlt.")?;
    let copied = io::copy(&mut stdout.take(limit + 1), &mut output);
    if !matches!(&copied, Ok(count) if *count <= limit) {
        let _ = child.kill();
    }
    let status = child.wait().map_err(|error| error.to_string())?;
    if copied.map_err(|error| error.to_string())? > limit || !status.success() {
        return Err("HTTPS-Download fehlgeschlagen oder zu groß.".into());
    }
    Ok(())
}

#[cfg(windows)]
fn system_curl() -> Result<std::path::PathBuf, String> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
    let mut buffer = [0; 260];
    // Die Systemfunktion schreibt höchstens die angegebene Zahl an UTF-16-Einheiten.
    let count = unsafe { GetSystemDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) } as usize;
    if count == 0 || count >= buffer.len() {
        return Err("Windows-Systemverzeichnis konnte nicht gelesen werden.".into());
    }
    Ok(std::path::PathBuf::from(std::ffi::OsString::from_wide(&buffer[..count])).join("curl.exe"))
}

#[cfg(not(windows))]
fn system_curl() -> Result<std::path::PathBuf, String> {
    Ok("/usr/bin/curl".into())
}
