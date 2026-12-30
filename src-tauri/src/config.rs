use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const BACKUP_LIMIT: usize = 10;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct DesktopPreferences {
    pub stay_resident: bool,
    pub show_badge_on_login: bool,
    pub hide_badge_in_fullscreen: bool,
    pub badge_size_percent: u32,
    pub badge_opacity_percent: u32,
    pub collapse_delay_ms: u32,
    pub shortcut: String,
}

impl Default for DesktopPreferences {
    fn default() -> Self {
        Self {
            stay_resident: false,
            show_badge_on_login: false,
            hide_badge_in_fullscreen: true,
            badge_size_percent: 100,
            badge_opacity_percent: 100,
            collapse_delay_ms: 900,
            shortcut: String::new(),
        }
    }
}

impl DesktopPreferences {
    pub fn validate(&self) -> Result<(), String> {
        if !(75..=150).contains(&self.badge_size_percent)
            || !(30..=100).contains(&self.badge_opacity_percent)
            || self.collapse_delay_ms > 10_000
        {
            return Err(
                "角标大小应为 75–150%，透明度应为 30–100%，收起延迟应为 0–10000 毫秒".into(),
            );
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppEntry {
    pub id: String,
    pub name: String,
    pub path: String,
    pub args: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub working_dir: Option<String>,
    pub enabled: bool,
    pub delay_seconds: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Mode {
    pub id: String,
    pub name: String,
    pub icon_emoji: String,
    pub color: String,
    pub auto_start: bool,
    pub apps: Vec<AppEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub modes: Vec<Mode>,
    pub exit_delay_minutes: u32,
    pub auto_start_enabled: bool,
    #[serde(default)]
    pub desktop: DesktopPreferences,
}

/// 旧格式（用于迁移）
#[derive(Debug, Clone, Serialize, Deserialize)]
struct LegacyAppConfig {
    apps: Vec<AppEntry>,
    #[serde(default = "default_exit_delay")]
    exit_delay_minutes: u32,
    #[serde(default = "default_true")]
    auto_start_enabled: bool,
}

fn default_exit_delay() -> u32 {
    5
}
fn default_true() -> bool {
    true
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            modes: vec![Mode {
                id: "default".to_string(),
                name: "默认模式".to_string(),
                icon_emoji: "📋".to_string(),
                color: "#3B82F6".to_string(),
                auto_start: true,
                apps: Vec::new(),
            }],
            exit_delay_minutes: 5,
            auto_start_enabled: false,
            desktop: DesktopPreferences::default(),
        }
    }
}

pub(crate) fn config_dir() -> PathBuf {
    let base = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
    // Keep the existing data location so renaming Sofsta does not discard user modes or runtime records.
    base.join("AutoStartManager")
}

fn config_path() -> PathBuf {
    config_dir().join("config.json")
}

#[derive(Serialize)]
pub struct ConfigBackup {
    pub id: String,
    pub timestamp_ms: u64,
}

fn backup_files(dir: &Path) -> Result<Vec<ConfigBackup>, String> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Err(error) => return Err(format!("读取配置备份失败: {error}")),
    };
    let mut backups: Vec<_> = entries
        .flatten()
        .filter_map(|entry| {
            let id = entry.file_name().into_string().ok()?;
            let (millis, suffix) = id.strip_suffix(".json")?.split_once('-')?;
            uuid::Uuid::parse_str(suffix).ok()?;
            Some(ConfigBackup {
                timestamp_ms: millis.parse().ok()?,
                id,
            })
        })
        .collect();
    backups.sort_by(|a, b| b.id.cmp(&a.id));
    Ok(backups)
}

pub fn list_backups() -> Result<Vec<ConfigBackup>, String> {
    backup_files(&config_dir().join("backups"))
}

pub fn read_backup(id: &str) -> Result<AppConfig, String> {
    let dir = config_dir().join("backups");
    if !backup_files(&dir)?.iter().any(|backup| backup.id == id) {
        return Err("未找到该配置备份".into());
    }
    let content = fs::read_to_string(dir.join(id)).map_err(|e| format!("读取配置备份失败: {e}"))?;
    AppConfig::parse(&content).ok_or_else(|| "配置备份格式无效".into())
}

fn atomic_write(path: &Path, content: &[u8]) -> std::io::Result<()> {
    let temporary = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
    let result = (|| {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        file.write_all(content)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

impl AppConfig {
    pub fn load() -> Self {
        fs::read_to_string(config_path())
            .ok()
            .and_then(|content| Self::parse(&content))
            .unwrap_or_default()
    }

    fn parse(content: &str) -> Option<Self> {
        if let Ok(config) = serde_json::from_str::<Self>(content) {
            return (!config.modes.is_empty() && config.desktop.validate().is_ok())
                .then_some(config);
        }
        let legacy: LegacyAppConfig = serde_json::from_str(content).ok()?;
        let mut config = Self {
            exit_delay_minutes: legacy.exit_delay_minutes,
            auto_start_enabled: legacy.auto_start_enabled,
            ..Self::default()
        };
        config.modes[0].apps = legacy.apps;
        Some(config)
    }

    /// 保存配置文件
    pub fn save(&self) -> Result<(), String> {
        self.save_to(&config_path(), false)
    }

    pub fn restore(&self) -> Result<(), String> {
        self.save_to(&config_path(), true)
    }

    fn save_to(&self, path: &Path, restoring: bool) -> Result<(), String> {
        let dir = path.parent().ok_or("配置目录无效")?;
        fs::create_dir_all(dir).map_err(|e| format!("创建配置目录失败: {}", e))?;

        let json = serde_json::to_string_pretty(self).map_err(|e| format!("序列化失败: {}", e))?;
        let backup_dir = dir.join("backups");
        match fs::read(path) {
            Ok(previous) if previous == json.as_bytes() => return Ok(()),
            Ok(previous)
                if std::str::from_utf8(&previous)
                    .ok()
                    .and_then(Self::parse)
                    .is_some() =>
            {
                fs::create_dir_all(&backup_dir).map_err(|e| format!("创建备份目录失败: {e}"))?;
                let millis = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis();
                let id = format!("{millis}-{}.json", uuid::Uuid::new_v4());
                atomic_write(&backup_dir.join(id), &previous)
                    .map_err(|e| format!("自动备份配置失败: {e}"))?;
            }
            Ok(_) if !restoring => return Err("当前配置无效，请先从备份恢复".into()),
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("读取当前配置失败: {error}")),
        }
        atomic_write(path, json.as_bytes()).map_err(|e| format!("写入配置文件失败: {e}"))?;
        if let Ok(backups) = backup_files(&backup_dir) {
            for backup in backups.into_iter().skip(BACKUP_LIMIT) {
                let _ = fs::remove_file(backup_dir.join(backup.id));
            }
        }
        Ok(())
    }

    /// 通过 exe 路径提取程序名称
    pub fn extract_name(path: &str) -> String {
        std::path::Path::new(path)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Unknown")
            .to_string()
    }

    /// 查找模式
    pub fn find_mode(&self, mode_id: &str) -> Option<&Mode> {
        self.modes.iter().find(|m| m.id == mode_id)
    }

    /// 查找模式（可变）
    pub fn find_mode_mut(&mut self, mode_id: &str) -> Option<&mut Mode> {
        self.modes.iter_mut().find(|m| m.id == mode_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn former_mode_configs_preserve_their_login_setting() {
        let original = AppConfig::default();
        let mut old = serde_json::to_value(original).unwrap();
        let old = old.as_object_mut().unwrap();
        old.remove("desktop");
        old.insert("auto_start_enabled".into(), true.into());
        old.insert("silent_launch".into(), false.into());
        let config = AppConfig::parse(&serde_json::to_string(old).unwrap()).unwrap();
        assert!(config.auto_start_enabled);
        assert!(!config.desktop.stay_resident);
        assert!(!config.desktop.show_badge_on_login);
    }

    #[test]
    fn backup_preserves_previous_config_and_allows_recovery_from_corruption() {
        let dir = std::env::temp_dir().join(format!("sofsta-config-{}", uuid::Uuid::new_v4()));
        let path = dir.join("config.json");
        let initial = AppConfig::default();
        initial.save_to(&path, false).unwrap();
        let mut changed = initial.clone();
        changed.desktop.collapse_delay_ms = 2000;
        changed.save_to(&path, false).unwrap();
        let backup_dir = dir.join("backups");
        let backups = backup_files(&backup_dir).unwrap();
        assert_eq!(backups.len(), 1);
        let backup = fs::read_to_string(backup_dir.join(&backups[0].id)).unwrap();
        let saved = AppConfig::parse(&backup).unwrap();
        assert_eq!(
            saved.desktop.collapse_delay_ms,
            initial.desktop.collapse_delay_ms
        );

        fs::write(&path, [0xff, 0xfe]).unwrap();
        assert!(initial.save_to(&path, false).is_err());
        assert_eq!(fs::read(&path).unwrap(), [0xff, 0xfe]);
        saved.save_to(&path, true).unwrap();
        assert_eq!(
            AppConfig::parse(&fs::read_to_string(&path).unwrap())
                .unwrap()
                .desktop
                .collapse_delay_ms,
            900
        );
        assert_eq!(backup_files(&backup_dir).unwrap().len(), 1);
        for entry in fs::read_dir(backup_dir).unwrap() {
            fs::remove_file(entry.unwrap().path()).unwrap();
        }
        fs::remove_dir(dir.join("backups")).unwrap();
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn existing_entries_without_working_directory_still_load() {
        let entry: AppEntry = serde_json::from_str(
            r#"{"id":"old","name":"Example","path":"C:\\Example.exe","args":"","enabled":true,"delay_seconds":5}"#,
        )
        .unwrap();
        assert!(entry.working_dir.is_none());
        assert_eq!(entry.delay_seconds, 5);
    }

    #[test]
    fn discovered_launch_metadata_survives_config_round_trip() {
        let mut config = AppConfig::default();
        config.modes[0].apps.push(AppEntry {
            id: "discovered".into(),
            name: "中文软件".into(),
            path: r"C:\Program Files\Example\app.exe".into(),
            args: r#"--profile "工作 配置""#.into(),
            working_dir: Some(r"C:\Program Files\Example".into()),
            enabled: true,
            delay_seconds: 5,
        });
        let saved = serde_json::to_string(&config).unwrap();
        let loaded: AppConfig = serde_json::from_str(&saved).unwrap();
        let app = &loaded.modes[0].apps[0];
        assert_eq!(app.name, "中文软件");
        assert_eq!(app.args, r#"--profile "工作 配置""#);
        assert_eq!(
            app.working_dir.as_deref(),
            Some(r"C:\Program Files\Example")
        );
    }
}
