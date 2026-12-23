//! Durable disk spool with quarantine isolation so corrupt manifests or permanently
//! rejected HTTP 4xx payloads NEVER head-of-line block newer activity events.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, bail};
use eyes_on_me_shared::ActivityEvent;
use serde::{Deserialize, Serialize};
use tokio::{fs, sync::Notify};
use tracing::warn;

use crate::screenshot::CapturedScreenshot;

const MANIFEST_FILE: &str = "delivery.json";
const QUARANTINE_DIR: &str = "quarantine";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SpoolConfig {
    #[serde(default = "default_spool_max_bytes")]
    pub max_bytes: u64,
}

impl Default for SpoolConfig {
    fn default() -> Self {
        Self {
            max_bytes: default_spool_max_bytes(),
        }
    }
}

fn default_spool_max_bytes() -> u64 {
    512 * 1024 * 1024
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpoolScreenshot {
    pub file_name: String,
    pub mime_type: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpoolManifest {
    pub event: ActivityEvent,
    pub screenshot: Option<SpoolScreenshot>,
}

pub struct SpoolItem {
    pub path: PathBuf,
    pub manifest: SpoolManifest,
}

#[derive(Clone)]
pub struct DeliverySpool {
    root: Arc<PathBuf>,
    max_bytes: u64,
    pub changed: Arc<Notify>,
}

impl DeliverySpool {
    pub fn new(root: PathBuf, config: &SpoolConfig) -> Self {
        Self {
            root: Arc::new(root),
            max_bytes: config
                .max_bytes
                .clamp(16 * 1024 * 1024, 64 * 1024 * 1024 * 1024),
            changed: Arc::new(Notify::new()),
        }
    }

    pub async fn persist(
        &self,
        event: ActivityEvent,
        screenshot: Option<CapturedScreenshot>,
    ) -> Result<()> {
        fs::create_dir_all(self.root.as_path()).await?;
        let estimated = serde_json::to_vec(&event)?.len() as u64
            + screenshot
                .as_ref()
                .map(|item| item.bytes.len() as u64)
                .unwrap_or(0);
        let used = directory_size(self.root.as_path()).await?;
        if used.saturating_add(estimated) > self.max_bytes {
            bail!(
                "delivery spool is full ({} MiB / {} MiB)",
                used / 1024 / 1024,
                self.max_bytes / 1024 / 1024
            );
        }

        let event_id = &event.event_id;
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis();
        let temporary = self.root.join(format!(".tmp-{event_id}"));
        let destination = self.root.join(format!("{stamp:020}-{event_id}"));
        if fs::try_exists(&temporary).await.unwrap_or(false) {
            fs::remove_dir_all(&temporary).await?;
        }
        fs::create_dir(&temporary).await?;

        let screenshot_manifest = if let Some(screenshot) = screenshot {
            let extension = if screenshot.mime_type == "image/jpeg" {
                "jpg"
            } else {
                "png"
            };
            let file_name = format!("screenshot.{extension}");
            fs::write(temporary.join(&file_name), screenshot.bytes).await?;
            Some(SpoolScreenshot {
                file_name,
                mime_type: screenshot.mime_type,
            })
        } else {
            None
        };
        let manifest = SpoolManifest {
            event,
            screenshot: screenshot_manifest,
        };
        fs::write(
            temporary.join(MANIFEST_FILE),
            serde_json::to_vec_pretty(&manifest)?,
        )
        .await?;
        fs::rename(&temporary, &destination).await?;
        self.changed.notify_one();
        Ok(())
    }

    /// Returns the oldest valid spool item, automatically quarantining any corrupt
    /// entry so it never stalls the queue.
    pub async fn oldest(&self) -> Result<Option<SpoolItem>> {
        fs::create_dir_all(self.root.as_path()).await?;
        let mut reader = fs::read_dir(self.root.as_path()).await?;
        let mut paths = Vec::new();
        while let Some(entry) = reader.next_entry().await? {
            let name = entry.file_name();
            let name_str = name.to_string_lossy();
            if name_str.starts_with('.') || name_str == QUARANTINE_DIR {
                continue;
            }
            if entry.file_type().await?.is_dir() {
                paths.push(entry.path());
            }
        }
        paths.sort();

        for path in paths {
            match read_manifest(&path).await {
                Ok(manifest) => return Ok(Some(SpoolItem { path, manifest })),
                Err(error) => {
                    warn!(path = %path.display(), error = %error, "quarantining corrupt spool entry");
                    let _ = self.quarantine_path(&path, &error.to_string()).await;
                }
            }
        }
        Ok(None)
    }

    pub async fn remove(&self, item: &SpoolItem) -> Result<()> {
        fs::remove_dir_all(&item.path).await?;
        self.changed.notify_waiters();
        Ok(())
    }

    pub async fn quarantine(&self, item: &SpoolItem, reason: &str) -> Result<()> {
        self.quarantine_path(&item.path, reason).await?;
        self.changed.notify_waiters();
        Ok(())
    }

    async fn quarantine_path(&self, item_path: &Path, reason: &str) -> Result<()> {
        let dir = self.root.join(QUARANTINE_DIR);
        fs::create_dir_all(&dir).await?;
        let name = item_path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "unknown".to_string());
        let target = dir.join(&name);
        if fs::try_exists(&target).await.unwrap_or(false) {
            let _ = fs::remove_dir_all(&target).await;
        }
        fs::rename(item_path, &target).await?;
        let _ = fs::write(target.join("error.txt"), reason.as_bytes()).await;
        Ok(())
    }

    pub async fn pending_count(&self) -> usize {
        let Ok(mut reader) = fs::read_dir(self.root.as_path()).await else {
            return 0;
        };
        let mut count = 0;
        while let Ok(Some(entry)) = reader.next_entry().await {
            let name = entry.file_name();
            let name_str = name.to_string_lossy();
            if name_str.starts_with('.') || name_str == QUARANTINE_DIR {
                continue;
            }
            if entry
                .file_type()
                .await
                .map(|kind| kind.is_dir())
                .unwrap_or(false)
            {
                count += 1;
            }
        }
        count
    }
}

async fn read_manifest(path: &Path) -> Result<SpoolManifest> {
    let bytes = fs::read(path.join(MANIFEST_FILE))
        .await
        .with_context(|| format!("failed to read spool manifest {}", path.display()))?;
    let manifest: SpoolManifest = serde_json::from_slice(&bytes)
        .with_context(|| format!("failed to parse spool manifest {}", path.display()))?;
    if let Some(ref sc) = manifest.screenshot
        && !fs::try_exists(path.join(&sc.file_name))
            .await
            .unwrap_or(false)
    {
        bail!("missing spool screenshot file {}", sc.file_name);
    }
    Ok(manifest)
}

async fn directory_size(root: &Path) -> Result<u64> {
    let mut total = 0u64;
    let mut directories = vec![root.to_path_buf()];
    while let Some(directory) = directories.pop() {
        let mut reader = match fs::read_dir(directory).await {
            Ok(reader) => reader,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error.into()),
        };
        while let Some(entry) = reader.next_entry().await? {
            let metadata = entry.metadata().await?;
            if metadata.is_dir() {
                directories.push(entry.path());
            } else {
                total = total.saturating_add(metadata.len());
            }
        }
    }
    Ok(total)
}

#[cfg(test)]
mod tests {
    use eyes_on_me_shared::{ActivityApp, ActivityKind, Platform, PresenceState};
    use time::OffsetDateTime;

    use super::*;

    #[tokio::test]
    async fn quarantines_corrupt_item_without_blocking_valid_item() {
        let root = std::env::temp_dir().join(format!("eyes-spool-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(root.join("00000000000000000001-bad"))
            .await
            .unwrap();
        fs::write(
            root.join("00000000000000000001-bad/delivery.json"),
            b"{not-json",
        )
        .await
        .unwrap();

        let spool = DeliverySpool::new(root.clone(), &SpoolConfig::default());
        let valid_event = ActivityEvent {
            event_id: "good-1".into(),
            ts: OffsetDateTime::now_utc(),
            device_id: "d1".into(),
            agent_name: "agent".into(),
            platform: Platform::Macos,
            kind: ActivityKind::ForegroundChanged,
            app: ActivityApp {
                id: "app".into(),
                name: "App".into(),
                title: None,
                pid: None,
            },
            window_title: None,
            browser: None,
            presence: PresenceState::Active,
            source: "test".into(),
        };
        spool.persist(valid_event, None).await.unwrap();

        let next = spool.oldest().await.unwrap().expect("should yield valid item");
        assert_eq!(next.manifest.event.event_id, "good-1");
        assert!(root.join("quarantine/00000000000000000001-bad").is_dir());

        let _ = fs::remove_dir_all(&root).await;
    }
}
