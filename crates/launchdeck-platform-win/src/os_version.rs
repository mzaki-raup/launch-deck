//! The Windows version, for crash reports (DESIGN §12.3).

use windows::Wdk::System::SystemServices::RtlGetVersion;
use windows::Win32::System::SystemInformation::OSVERSIONINFOW;

/// "Windows 10.0 build 26300". `RtlGetVersion` reports the real version;
/// `GetVersionExW` lies to an exe without a compatibility manifest.
pub fn windows_build() -> String {
    let mut info = OSVERSIONINFOW {
        dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    // SAFETY: `info` is a valid, writable OSVERSIONINFOW whose size field is
    // set, which is all RtlGetVersion requires; it only writes into it.
    let status = unsafe { RtlGetVersion(&mut info) };
    if status.is_ok() {
        format!(
            "Windows {}.{} build {}",
            info.dwMajorVersion, info.dwMinorVersion, info.dwBuildNumber
        )
    } else {
        "Windows (version unknown)".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_a_build_number() {
        let s = windows_build();
        assert!(s.starts_with("Windows 10.0 build "), "{s}");
    }
}
