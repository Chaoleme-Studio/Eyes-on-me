use std::{io::ErrorKind, path::Path, time::Duration};

use anyhow::{Context, bail};
use eyes_on_me_shared::ActivityEvent;
use image::{DynamicImage, GenericImageView, ImageFormat, codecs::jpeg::JpegEncoder};
use serde::{Deserialize, Serialize};
use tokio::{fs, process::Command, time::timeout};
use uuid::Uuid;

const CAPTURE_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ScreenshotConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_cooldown_secs")]
    pub cooldown_secs: u64,
    #[serde(default)]
    pub format: ScreenshotFormat,
    #[serde(default = "default_max_width")]
    pub max_width: u32,
    #[serde(default = "default_jpeg_quality")]
    pub jpeg_quality: u8,
    #[serde(default)]
    pub display: ScreenshotDisplay,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ScreenshotFormat {
    Png,
    #[default]
    Jpeg,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ScreenshotDisplay {
    #[default]
    Active,
    Primary,
    All,
}

impl Default for ScreenshotConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            cooldown_secs: default_cooldown_secs(),
            format: ScreenshotFormat::default(),
            max_width: default_max_width(),
            jpeg_quality: default_jpeg_quality(),
            display: ScreenshotDisplay::default(),
        }
    }
}

impl ScreenshotConfig {
    pub fn normalize(&mut self) {
        self.cooldown_secs = self.cooldown_secs.clamp(15, 3_600);
        self.max_width = self.max_width.clamp(640, 7_680);
        self.jpeg_quality = self.jpeg_quality.clamp(40, 95);
    }
}

fn default_cooldown_secs() -> u64 {
    30
}
fn default_max_width() -> u32 {
    1920
}
fn default_jpeg_quality() -> u8 {
    78
}

#[derive(Debug, Clone)]
pub struct CapturedScreenshot {
    pub mime_type: String,
    pub bytes: Vec<u8>,
}

pub async fn capture(
    config: &ScreenshotConfig,
    event: &ActivityEvent,
) -> anyhow::Result<CapturedScreenshot> {
    #[cfg(target_os = "macos")]
    {
        // Silent preflight check so missing Screen Recording permission never spams macOS popups.
        if !has_screen_capture_permission() {
            bail!("macOS screen capture permission is missing; skipping screenshot silently");
        }
    }
    let path = std::env::temp_dir().join(format!("eyes-on-me-{}.png", Uuid::new_v4()));
    let result = capture_to_path(&path, config.display, event.app.pid).await;
    let raw = match result {
        Ok(()) => fs::read(&path)
            .await
            .context("failed to read captured screenshot"),
        Err(err) => Err(err),
    };
    let _ = fs::remove_file(&path).await;
    encode(raw?, config)
}

fn encode(bytes: Vec<u8>, config: &ScreenshotConfig) -> anyhow::Result<CapturedScreenshot> {
    let mut image = image::load_from_memory_with_format(&bytes, ImageFormat::Png)
        .context("captured screenshot was not valid PNG")?;
    let (width, height) = image.dimensions();
    if width > config.max_width {
        let next_height =
            ((u64::from(height) * u64::from(config.max_width)) / u64::from(width)).max(1) as u32;
        image = image.resize(
            config.max_width,
            next_height,
            image::imageops::FilterType::Triangle,
        );
    }
    match config.format {
        ScreenshotFormat::Png => encode_png(image),
        ScreenshotFormat::Jpeg => encode_jpeg(image, config.jpeg_quality),
    }
}

fn encode_png(image: DynamicImage) -> anyhow::Result<CapturedScreenshot> {
    let mut cursor = std::io::Cursor::new(Vec::new());
    image.write_to(&mut cursor, ImageFormat::Png)?;
    Ok(CapturedScreenshot {
        mime_type: "image/png".to_string(),
        bytes: cursor.into_inner(),
    })
}

fn encode_jpeg(image: DynamicImage, quality: u8) -> anyhow::Result<CapturedScreenshot> {
    let mut bytes = Vec::new();
    JpegEncoder::new_with_quality(&mut bytes, quality).encode_image(&image)?;
    Ok(CapturedScreenshot {
        mime_type: "image/jpeg".to_string(),
        bytes,
    })
}

pub fn visual_hash(image: &DynamicImage) -> String {
    let gray = image
        .resize_exact(9, 8, image::imageops::FilterType::Triangle)
        .to_luma8();
    let mut hash = 0u64;
    for y in 0..8 {
        for x in 0..8 {
            hash <<= 1;
            if gray.get_pixel(x, y)[0] > gray.get_pixel(x + 1, y)[0] {
                hash |= 1;
            }
        }
    }
    format!("{hash:016x}")
}

#[cfg(target_os = "macos")]
async fn capture_to_path(
    path: &Path,
    display: ScreenshotDisplay,
    pid: Option<u32>,
) -> anyhow::Result<()> {
    let mut command = Command::new("/usr/sbin/screencapture");
    command.arg("-x").arg("-t").arg("png");
    match display {
        ScreenshotDisplay::Active => {
            if let Some(window_id) = pid
                .and_then(|value| i32::try_from(value).ok())
                .and_then(eyes_on_me_capture::platform::macos_native::frontmost_window_id)
            {
                command.arg("-o").arg("-l").arg(window_id.to_string());
            } else {
                command.arg("-m");
            }
        }
        ScreenshotDisplay::Primary => {
            command.arg("-m");
        }
        ScreenshotDisplay::All => {}
    }
    command.arg(path);
    run_command(&mut command).await
}

#[cfg(target_os = "windows")]
async fn capture_to_path(
    path: &Path,
    _display: ScreenshotDisplay,
    _pid: Option<u32>,
) -> anyhow::Result<()> {
    let script = r#"Add-Type -AssemblyName System.Windows.Forms; Add-Type -AssemblyName System.Drawing; $b=[System.Windows.Forms.SystemInformation]::VirtualScreen; $i=New-Object System.Drawing.Bitmap $b.Width,$b.Height; $g=[System.Drawing.Graphics]::FromImage($i); $g.CopyFromScreen($b.Location,[System.Drawing.Point]::Empty,$b.Size); $i.Save($args[0],[System.Drawing.Imaging.ImageFormat]::Png); $g.Dispose(); $i.Dispose()"#;
    run_command(
        Command::new("powershell.exe")
            .arg("-NoProfile")
            .arg("-NonInteractive")
            .arg("-Command")
            .arg(script)
            .arg(path),
    )
    .await
}

#[cfg(target_os = "linux")]
async fn capture_to_path(
    path: &Path,
    _display: ScreenshotDisplay,
    _pid: Option<u32>,
) -> anyhow::Result<()> {
    let mut attempts = Vec::new();
    let mut commands = [
        command("gnome-screenshot", &["-f"], path),
        command("spectacle", &["-b", "-n", "-o"], path),
        command("grim", &[], path),
        command("scrot", &[], path),
    ];
    for command in &mut commands {
        match run_command(command).await {
            Ok(()) => return Ok(()),
            Err(err) => attempts.push(err.to_string()),
        }
    }
    bail!(
        "no supported Linux screenshot provider succeeded: {}",
        attempts.join("; ")
    )
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
async fn capture_to_path(
    _path: &Path,
    _display: ScreenshotDisplay,
    _pid: Option<u32>,
) -> anyhow::Result<()> {
    bail!("screenshots are not supported on this platform")
}

#[cfg(target_os = "linux")]
fn command(program: &str, arguments: &[&str], path: &Path) -> Command {
    let mut command = Command::new(program);
    command.args(arguments).arg(path);
    command
}

#[cfg(target_os = "macos")]
#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGPreflightScreenCaptureAccess() -> bool;
}

#[cfg(target_os = "macos")]
pub fn has_screen_capture_permission() -> bool {
    unsafe { CGPreflightScreenCaptureAccess() }
}

#[cfg(not(target_os = "macos"))]
pub fn has_screen_capture_permission() -> bool {
    true
}

pub fn permission_status() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        if has_screen_capture_permission() {
            "granted"
        } else {
            "missing"
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        "not_required"
    }
}

async fn run_command(command: &mut Command) -> anyhow::Result<()> {
    let output = match timeout(CAPTURE_TIMEOUT, command.output()).await {
        Ok(Ok(output)) => output,
        Ok(Err(err)) if err.kind() == ErrorKind::NotFound => {
            bail!("screenshot command is not installed")
        }
        Ok(Err(err)) => return Err(err.into()),
        Err(_) => bail!("screenshot command timed out"),
    };
    if !output.status.success() {
        bail!(
            "screenshot command exited with {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(())
}
