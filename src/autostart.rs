use std::path::Path;

pub fn set_autostart(enabled: bool, start_hidden: bool) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    set_autostart_for_exe(&exe, enabled, start_hidden)
}

#[cfg(target_os = "windows")]
pub fn set_autostart_for_exe(exe_path: &Path, enabled: bool, start_hidden: bool) -> Result<(), String> {
    use windows::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_WRITE, REG_SZ, RegCloseKey, RegCreateKeyExW, RegDeleteValueW,
        RegSetValueExW,
    };
    use windows::core::PCWSTR;

    const RUN_SUBKEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
    const VALUE_NAME: &str = "Hush";

    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    let subkey = to_wide(RUN_SUBKEY);
    let name = to_wide(VALUE_NAME);
    let mut hkey = HKEY::default();

    unsafe {
        let status = RegCreateKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            Some(0),
            None,
            Default::default(),
            KEY_WRITE,
            None,
            &mut hkey,
            None,
        );
        if status.is_err() {
            return Err(format!("Failed opening Run registry key: {status:?}"));
        }

        let res = if enabled {
            let cmd = if start_hidden {
                format!("\"{}\" --hidden", exe_path.display())
            } else {
                format!("\"{}\"", exe_path.display())
            };
            let wide_cmd = to_wide(&cmd);
            let bytes: &[u8] =
                std::slice::from_raw_parts(wide_cmd.as_ptr() as *const u8, wide_cmd.len() * 2);
            let st = RegSetValueExW(hkey, PCWSTR(name.as_ptr()), Some(0), REG_SZ, Some(bytes));
            if st.is_err() {
                Err(format!("Failed setting Run registry value: {st:?}"))
            } else {
                Ok(())
            }
        } else {
            let _ = RegDeleteValueW(hkey, PCWSTR(name.as_ptr()));
            Ok(())
        };

        let _ = RegCloseKey(hkey);
        res
    }
}

#[cfg(target_os = "macos")]
pub fn set_autostart_for_exe(exe_path: &Path, enabled: bool, start_hidden: bool) -> Result<(), String> {
    use directories::BaseDirs;

    let home = BaseDirs::new()
        .map(|b| b.home_dir().to_path_buf())
        .ok_or_else(|| "Could not determine home directory".to_string())?;
    let agents_dir = home.join("Library").join("LaunchAgents");
    let plist_path = agents_dir.join("com.hush.dictation.plist");

    if !enabled {
        if plist_path.exists() {
            let _ = std::fs::remove_file(&plist_path);
        }
        return Ok(());
    }

    std::fs::create_dir_all(&agents_dir)
        .map_err(|e| format!("Failed creating LaunchAgents directory: {e}"))?;

    let escaped_exe = xml_escape(&exe_path.display().to_string());
    let extra_arg = if start_hidden {
        "\n        <string>--hidden</string>"
    } else {
        ""
    };
    let plist = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>com.hush.dictation</string>
    <key>ProgramArguments</key>
    <array>
        <string>{escaped_exe}</string>{extra_arg}
    </array>
    <key>RunAtLoad</key>
    <true/>
    <key>KeepAlive</key>
    <false/>
    <key>ProcessType</key>
    <string>Interactive</string>
</dict>
</plist>
"#
    );

    std::fs::write(&plist_path, plist)
        .map_err(|e| format!("Failed writing LaunchAgent plist: {e}"))
}

#[cfg(target_os = "macos")]
fn xml_escape(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
pub fn set_autostart_for_exe(exe_path: &Path, enabled: bool, start_hidden: bool) -> Result<(), String> {
    use directories::BaseDirs;

    let config_dir = BaseDirs::new()
        .map(|b| b.config_dir().to_path_buf())
        .ok_or_else(|| "Could not determine XDG config directory".to_string())?;
    let autostart_dir = config_dir.join("autostart");
    let desktop_path = autostart_dir.join("hush.desktop");

    if !enabled {
        if desktop_path.exists() {
            let _ = std::fs::remove_file(&desktop_path);
        }
        return Ok(());
    }

    std::fs::create_dir_all(&autostart_dir)
        .map_err(|e| format!("Failed creating autostart directory: {e}"))?;

    let exec_line = if start_hidden {
        format!("\"{}\" --hidden", exe_path.display())
    } else {
        format!("\"{}\"", exe_path.display())
    };
    let desktop = format!(
        "[Desktop Entry]\n\
Type=Application\n\
Version=1.0\n\
Name=Hush\n\
Comment=Private local speech-to-text dictation\n\
Exec={exec_line}\n\
Icon=hush\n\
Terminal=false\n\
Categories=AudioVideo;Utility;\n\
X-GNOME-Autostart-enabled=true\n"
    );

    std::fs::write(&desktop_path, desktop)
        .map_err(|e| format!("Failed writing XDG autostart entry: {e}"))
}
