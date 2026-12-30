use crate::config::AppConfig;
use winreg::{enums::*, RegKey, RegValue};

const REG_KEY_PATH: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const APP_NAME: &str = "Sofsta";
const LEGACY_APP_NAME: &str = "AutoStartManager";

fn write_entry(key: &RegKey, name: &str, value: Option<&RegValue>) -> std::io::Result<()> {
    match value {
        Some(value) => key.set_raw_value(name, value),
        None => match key.delete_value(name) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            result => result,
        },
    }
}

fn read_entry(key: &RegKey, name: &str) -> std::io::Result<Option<RegValue>> {
    match key.get_raw_value(name) {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

pub fn save_startup_config(
    previous: &AppConfig,
    new: &AppConfig,
    restoring: bool,
) -> Result<(), String> {
    if !restoring
        && previous.auto_start_enabled == new.auto_start_enabled
        && previous.desktop.stay_resident == new.desktop.stay_resident
    {
        return new.save();
    }

    let enabled = new.auto_start_enabled || new.desktop.stay_resident;
    let hive = RegKey::predef(HKEY_CURRENT_USER);
    let key = match hive.open_subkey_with_flags(REG_KEY_PATH, KEY_READ | KEY_WRITE) {
        Ok(key) => key,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound && enabled => hive
            .create_subkey(REG_KEY_PATH)
            .map(|(key, _)| key)
            .map_err(|e| format!("创建登录启动项失败: {e}"))?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return if restoring { new.restore() } else { new.save() };
        }
        Err(error) => return Err(format!("打开登录启动项失败: {error}")),
    };
    let entries = [APP_NAME, LEGACY_APP_NAME].map(|name| read_entry(&key, name));
    let [current, legacy] = entries;
    let current = current.map_err(|e| format!("读取登录启动项失败: {e}"))?;
    let legacy = legacy.map_err(|e| format!("读取旧版登录启动项失败: {e}"))?;
    let result = (|| {
        if enabled {
            let exe = std::env::current_exe().map_err(|e| format!("获取程序路径失败: {e}"))?;
            key.set_value(APP_NAME, &format!("\"{}\" --login", exe.display()))
                .map_err(|e| format!("写入登录启动项失败: {e}"))?;
        } else {
            write_entry(&key, APP_NAME, None).map_err(|e| format!("删除登录启动项失败: {e}"))?;
        }
        write_entry(&key, LEGACY_APP_NAME, None)
            .map_err(|e| format!("删除旧版登录启动项失败: {e}"))?;
        if restoring {
            new.restore()
        } else {
            new.save()
        }
    })();
    if let Err(error) = result {
        let recover_current = write_entry(&key, APP_NAME, current.as_ref());
        let recover_legacy = write_entry(&key, LEGACY_APP_NAME, legacy.as_ref());
        return match recover_current.and(recover_legacy) {
            Ok(()) => Err(error),
            Err(rollback) => Err(format!("{error}。恢复原登录启动项失败: {rollback}")),
        };
    }
    Ok(())
}
