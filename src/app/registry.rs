//! The few registry values the app keeps, all of them for this person only (under
//! `HKEY_CURRENT_USER`), so no admin rights are needed.

use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, WIN32_ERROR};
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_DWORD, REG_SZ, REG_VALUE_TYPE, RRF_RT_REG_BINARY, RRF_RT_REG_SZ,
    RegDeleteKeyValueW, RegDeleteTreeW, RegGetValueW, RegSetKeyValueW,
};
use windows::core::HSTRING;

/// Where things are kept in the registry.
pub struct Keys<'a> {
    /// The programs Windows starts at sign-in.
    pub startup: &'a str,
    /// Which of those the person turned off in Task Manager or Settings.
    pub turned_off: &'a str,
    /// The app's line in Settings > Apps.
    pub installed: &'a str,
}

const EVERYDAY: Keys = Keys {
    startup: r"Software\Microsoft\Windows\CurrentVersion\Run",
    turned_off: r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run",
    installed: r"Software\Microsoft\Windows\CurrentVersion\Uninstall\DeskReplay",
};

/// A test copy writes beside them, where Windows takes no notice.
const TEST: Keys = Keys {
    startup: r"Software\DeskReplay.Test\Run",
    turned_off: r"Software\DeskReplay.Test\StartupApproved",
    installed: r"Software\DeskReplay.Test\Uninstall",
};

pub fn keys() -> &'static Keys<'static> {
    if cfg!(test) || super::system::test_home().is_some() {
        &TEST
    } else {
        &EVERYDAY
    }
}

fn done(result: WIN32_ERROR) -> Result<(), String> {
    result.ok().map_err(|e| e.message())
}

/// Deleting what is not there is fine.
fn gone(result: WIN32_ERROR) -> Result<(), String> {
    if result == ERROR_FILE_NOT_FOUND {
        Ok(())
    } else {
        done(result)
    }
}

pub fn text(key: &str, value: &str) -> Option<String> {
    let mut buffer = [0u16; 1024];
    let mut size = size_of_val(&buffer) as u32;
    let read = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(key),
            &HSTRING::from(value),
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    // The size counts the zero at the end.
    let length = (size as usize / 2).saturating_sub(1).min(buffer.len());
    read.is_ok()
        .then(|| String::from_utf16_lossy(&buffer[..length]))
}

/// The bytes of a binary value; empty if there is none.
pub fn bytes(key: &str, value: &str) -> Vec<u8> {
    let mut buffer = [0u8; 64];
    let mut size = buffer.len() as u32;
    let read = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(key),
            &HSTRING::from(value),
            RRF_RT_REG_BINARY,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if read.is_err() {
        return Vec::new();
    }
    buffer[..(size as usize).min(buffer.len())].to_vec()
}

fn set(key: &str, value: &str, kind: REG_VALUE_TYPE, data: &[u8]) -> Result<(), String> {
    done(unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(key),
            &HSTRING::from(value),
            kind.0,
            Some(data.as_ptr().cast()),
            data.len() as u32,
        )
    })
}

pub fn set_text(key: &str, value: &str, text: &str) -> Result<(), String> {
    let data: Vec<u8> = text
        .encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect();
    set(key, value, REG_SZ, &data)
}

pub fn set_number(key: &str, value: &str, number: u32) -> Result<(), String> {
    set(key, value, REG_DWORD, &number.to_le_bytes())
}

pub fn delete(key: &str, value: &str) -> Result<(), String> {
    gone(unsafe {
        RegDeleteKeyValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(key),
            &HSTRING::from(value),
        )
    })
}

/// Deletes a key with everything in it.
pub fn delete_key(key: &str) -> Result<(), String> {
    gone(unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(key)) })
}

#[cfg(test)]
pub mod tests {
    use windows::Win32::System::Registry::REG_BINARY;

    use super::*;

    /// A key of a test's own, deleted with it.
    pub struct Key(pub String);

    impl Key {
        pub fn new(name: &str) -> Self {
            let id = std::process::id();
            Self(format!(r"Software\DeskReplay.Test.{id}.{name}"))
        }
    }

    /// Only Task Manager writes one of these, so only tests need to.
    pub fn set_bytes(key: &str, value: &str, bytes: &[u8]) {
        set(key, value, REG_BINARY, bytes).unwrap();
    }

    impl Drop for Key {
        fn drop(&mut self) {
            let _ = delete_key(&self.0);
        }
    }

    #[test]
    fn text_is_read_back_as_written() {
        let key = Key::new("text");
        assert_eq!(text(&key.0, "Path"), None);
        set_text(&key.0, "Path", r#""C:\Ünï\a b.exe" --background"#).unwrap();
        let read = text(&key.0, "Path");
        assert_eq!(read.as_deref(), Some(r#""C:\Ünï\a b.exe" --background"#));
    }

    #[test]
    fn a_value_of_another_kind_is_not_read_as_text_or_bytes() {
        let key = Key::new("kind");
        set_number(&key.0, "Size", 1234).unwrap();
        assert_eq!(text(&key.0, "Size"), None);
        assert!(bytes(&key.0, "Size").is_empty());
    }

    #[test]
    fn deleting_twice_is_fine() {
        let key = Key::new("delete");
        set_text(&key.0, "Path", "x").unwrap();
        delete(&key.0, "Path").unwrap();
        assert_eq!(text(&key.0, "Path"), None);
        delete(&key.0, "Path").unwrap();
        delete_key(&key.0).unwrap();
        delete_key(&key.0).unwrap();
    }
}
