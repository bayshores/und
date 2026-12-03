//! Whether the text of a path that came from outside (an agent, an
//! agent's hook) names a network place or a device. Judged on the text
//! alone, before any file call: on Windows, even looking at a network
//! path such as `\\host\share\x` opens a connection to that computer
//! and sends the person's login to it.

/// `path`, as text only, names no network place or device: no `\\`
/// start (`\\host\share`, `\\?\UNC\...`, `\\.\pipe`) but the
/// `\\?\C:\` form of a drive that `canonicalize` gives on Windows, no
/// colon but after a drive letter, and no part named like a Windows
/// device (`CON`, `NUL`, `COM1`, ...). Judged the same on every system.
pub fn is_plain(path: &str) -> bool {
    let text = path.replace('/', "\\");
    let text = match text.strip_prefix("\\\\?\\") {
        Some(rest) if is_drive(rest) => rest.to_string(),
        _ => text,
    };
    if text.starts_with("\\\\") {
        return false;
    }
    let rest = match text.as_bytes() {
        [drive, b':', ..] if drive.is_ascii_alphabetic() => &text[2..],
        _ => &text[..],
    };
    !rest.contains(':') && !rest.split('\\').any(is_device_name)
}

/// `text` starts with a drive: `C:` alone or followed by `\`.
fn is_drive(text: &str) -> bool {
    match text.as_bytes() {
        [drive, b':'] => drive.is_ascii_alphabetic(),
        [drive, b':', b'\\', ..] => drive.is_ascii_alphabetic(),
        _ => false,
    }
}

/// A file name Windows takes as a device, with any extension.
fn is_device_name(part: &str) -> bool {
    let stem = part.split('.').next().unwrap_or("").trim_end_matches(' ');
    let upper = stem.to_uppercase();
    if matches!(
        upper.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) {
        return true;
    }
    let mut chars = upper.chars();
    let head: String = chars.by_ref().take(3).collect();
    let tail: Vec<char> = chars.collect();
    (head == "COM" || head == "LPT")
        && matches!(tail.as_slice(), [c] if c.is_ascii_digit() && *c != '0' || matches!(c, '¹' | '²' | '³'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_path_text_names_no_network_place_or_device() {
        for plain in [
            "shot.png",
            "screens/shot.png",
            "/tmp/shot.png",
            "C:\\Users\\me\\AppData\\Local\\Temp\\shot.png",
            "c:/temp/shot.png",
            "D:shot.png",
            "console.png",
            "com10.png",
            "lpt0.png",
            "\\\\?\\C:\\Users\\me\\shot.png",
        ] {
            assert!(is_plain(plain), "{plain}");
        }
        for odd in [
            "\\\\host\\share\\shot.png",
            "//host/share/shot.png",
            "\\\\?\\UNC\\host\\share\\shot.png",
            "\\\\.\\pipe\\name",
            "\\\\.\\COM1",
            "\\\\?\\GLOBALROOT\\Device\\x",
            "\\\\?\\C:shot.png:x",
            "\\\\?\\\\host\\share",
            "shot.png:hidden",
            "C:\\temp\\x:y.png",
            "CON",
            "nul.png",
            "screens/aux.txt",
            "Com1.png",
            "LPT9",
            "lpt\u{b9}.png",
            "con .png",
            "CONIN$",
        ] {
            assert!(!is_plain(odd), "{odd}");
        }
    }
}
