use std::path::Path;
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_SZ, REG_VALUE_TYPE,
};

const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const VALUE_NAME: &str = "PowerMonitor";

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(Some(0)).collect()
}

fn startup_command(exe: &Path) -> String {
    format!("\"{}\" --hidden", exe.display())
}

fn registry_error(action: &str, code: u32) -> String {
    format!("{action}失败（Windows 错误 {code}）")
}

fn open_key(subkey: &str, write: bool) -> Result<HKEY, String> {
    let mut key = 0;
    let access = KEY_QUERY_VALUE | if write { KEY_SET_VALUE } else { 0 };
    let status = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            wide(subkey).as_ptr(),
            0,
            access,
            &mut key,
        )
    };
    if status == ERROR_SUCCESS {
        Ok(key)
    } else {
        Err(registry_error("打开当前用户启动项", status))
    }
}

fn read_string(key: HKEY, name: &str) -> Result<Option<String>, String> {
    let mut size = 0;
    let mut kind: REG_VALUE_TYPE = 0;
    let name = wide(name);
    let status = unsafe {
        RegQueryValueExW(
            key,
            name.as_ptr(),
            std::ptr::null(),
            &mut kind,
            std::ptr::null_mut(),
            &mut size,
        )
    };
    if status == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    if status != ERROR_SUCCESS {
        return Err(registry_error("读取启动项", status));
    }
    if kind != REG_SZ || size < 2 || size > 32 * 1024 {
        return Ok(None);
    }
    let mut bytes = vec![0u8; size as usize];
    let status = unsafe {
        RegQueryValueExW(
            key,
            name.as_ptr(),
            std::ptr::null(),
            &mut kind,
            bytes.as_mut_ptr(),
            &mut size,
        )
    };
    if status != ERROR_SUCCESS {
        return Err(registry_error("读取启动项", status));
    }
    bytes.truncate(size as usize);
    let words: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .take_while(|word| *word != 0)
        .collect();
    Ok(Some(String::from_utf16_lossy(&words)))
}

fn write_string(key: HKEY, name: &str, value: &str) -> Result<(), String> {
    let name = wide(name);
    let value = wide(value);
    let status = unsafe {
        RegSetValueExW(
            key,
            name.as_ptr(),
            0,
            REG_SZ,
            value.as_ptr().cast(),
            (value.len() * 2) as u32,
        )
    };
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(registry_error("保存启动项", status))
    }
}

fn delete_value(key: HKEY, name: &str) -> Result<(), String> {
    let status = unsafe { RegDeleteValueW(key, wide(name).as_ptr()) };
    if status == ERROR_SUCCESS || status == ERROR_FILE_NOT_FOUND {
        Ok(())
    } else {
        Err(registry_error("移除启动项", status))
    }
}

pub fn is_enabled(exe: &Path) -> Result<bool, String> {
    let key = open_key(RUN_KEY, false)?;
    let stored = read_string(key, VALUE_NAME);
    unsafe { RegCloseKey(key) };
    Ok(stored? == Some(startup_command(exe)))
}

pub fn set_enabled(enabled: bool, exe: &Path) -> Result<(), String> {
    let key = open_key(RUN_KEY, true)?;
    let result = if enabled {
        write_string(key, VALUE_NAME, &startup_command(exe))
    } else {
        delete_value(key, VALUE_NAME)
    };
    unsafe { RegCloseKey(key) };
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};
    use windows_sys::Win32::System::Registry::{RegCreateKeyW, RegDeleteKeyW};

    struct TestKey {
        handle: HKEY,
        path: String,
    }

    impl Drop for TestKey {
        fn drop(&mut self) {
            unsafe {
                RegCloseKey(self.handle);
                RegDeleteKeyW(HKEY_CURRENT_USER, wide(&self.path).as_ptr());
            }
        }
    }

    static COUNTER: AtomicU32 = AtomicU32::new(0);
    const TEST_KEY: &str = "Software\\PowerMonitorSelfTest";

    #[test]
    fn startup_command_quotes_executable_and_runs_hidden() {
        assert_eq!(
            startup_command(Path::new(r"C:\Program Files\功率监控\PowerMonitor.exe")),
            "\"C:\\Program Files\\功率监控\\PowerMonitor.exe\" --hidden"
        );
    }

    #[test]
    fn registry_value_roundtrip_and_removal() {
        let suffix = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = format!("{TEST_KEY}{suffix}");
        let mut key = 0;
        assert_eq!(
            unsafe { RegCreateKeyW(HKEY_CURRENT_USER, wide(&path).as_ptr(), &mut key) },
            ERROR_SUCCESS
        );
        let guard = TestKey { handle: key, path };
        write_string(guard.handle, VALUE_NAME, "test value").unwrap();
        assert_eq!(
            read_string(guard.handle, VALUE_NAME).unwrap().as_deref(),
            Some("test value")
        );
        delete_value(guard.handle, VALUE_NAME).unwrap();
        assert_eq!(read_string(guard.handle, VALUE_NAME).unwrap(), None);
    }
}
