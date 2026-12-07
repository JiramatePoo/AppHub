//! Packaged (MSIX) app files by package family, through the app model API: never through PATH or the user's
//! App Execution Alias folder (both user-writable). Used to find `winget.exe` inside App Installer.

use crate::wide::{from_wide, wz};
use std::path::PathBuf;
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS};
use windows_sys::Win32::Storage::Packaging::Appx::{
    FindPackagesByPackageFamily, GetPackagePathByFullName, PACKAGE_FILTER_HEAD,
};

/// Install folders of every package of `family` registered for the current user.
fn package_paths(family: &str) -> Vec<(String, PathBuf)> {
    let fam = wz(family);
    let mut count = 0u32;
    let mut buf_len = 0u32;
    // SAFETY: first call asks for sizes; second fills buffers of those sizes.
    unsafe {
        let rc = FindPackagesByPackageFamily(
            fam.as_ptr(),
            PACKAGE_FILTER_HEAD,
            &mut count,
            null_mut(),
            &mut buf_len,
            null_mut(),
            null_mut(),
        );
        if rc != ERROR_INSUFFICIENT_BUFFER || count == 0 {
            return Vec::new();
        }
        let mut names: Vec<*mut u16> = vec![null_mut(); count as usize];
        let mut buf: Vec<u16> = vec![0; buf_len as usize];
        let mut props: Vec<u32> = vec![0; count as usize];
        if FindPackagesByPackageFamily(
            fam.as_ptr(),
            PACKAGE_FILTER_HEAD,
            &mut count,
            names.as_mut_ptr(),
            &mut buf_len,
            buf.as_mut_ptr(),
            props.as_mut_ptr(),
        ) != ERROR_SUCCESS
        {
            return Vec::new();
        }
        let mut out = Vec::new();
        for &n in names.iter().take(count as usize) {
            let full = crate::wide::from_pcwstr(n);
            let mut len = 0u32;
            GetPackagePathByFullName(n, &mut len, null_mut());
            if len == 0 {
                continue;
            }
            let mut p: Vec<u16> = vec![0; len as usize];
            if GetPackagePathByFullName(n, &mut len, p.as_mut_ptr()) == ERROR_SUCCESS {
                out.push((full, PathBuf::from(from_wide(&p))));
            }
        }
        out
    }
}

/// Version part of a package full name (`Name_1.29.379.0_x64__publisher`) as numbers, for picking the newest.
fn version_of(full_name: &str) -> Vec<u64> {
    full_name
        .split('_')
        .nth(1)
        .unwrap_or("")
        .split('.')
        .map(|p| p.parse().unwrap_or(0))
        .collect()
}

/// `file` inside the newest package of `family`, only when that package lives under
/// `<Program Files>\WindowsApps` (admin-protected; development-mode registrations live elsewhere).
pub fn file_in_newest(family: &str, file: &str) -> Option<PathBuf> {
    let apps = crate::paths::program_files().ok()?.join("WindowsApps");
    let apps_l = apps.to_string_lossy().to_lowercase();
    let mut v: Vec<(String, PathBuf)> = package_paths(family)
        .into_iter()
        .filter(|(_, p)| p.to_string_lossy().to_lowercase().starts_with(&apps_l))
        .collect();
    v.sort_by_key(|(n, _)| std::cmp::Reverse(version_of(n)));
    v.into_iter().map(|(_, p)| p.join(file)).find(|f| f.is_file())
}

/// App Installer's `winget.exe` (looked up again before every use: a Store update of App Installer removes the old
/// versioned folder).
pub fn winget_exe() -> Option<PathBuf> {
    file_in_newest("Microsoft.DesktopAppInstaller_8wekyb3d8bbwe", "winget.exe")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_parsing_orders_numerically() {
        assert!(
            version_of("Microsoft.DesktopAppInstaller_1.29.379.0_x64__8wekyb3d8bbwe")
                > version_of("Microsoft.DesktopAppInstaller_1.9.25200.0_x64__8wekyb3d8bbwe")
        );
        assert_eq!(
            version_of("garbage"),
            Vec::<u64>::new().into_iter().chain([0]).collect::<Vec<_>>()
        );
    }

    #[test]
    fn finds_winget_on_this_pc() {
        // App Installer ships with Windows 11; on a runner without it the lookup must just return None.
        if let Some(p) = winget_exe() {
            assert!(p.ends_with("winget.exe"));
            assert!(p.to_string_lossy().to_lowercase().contains("windowsapps"));
        }
    }
}
