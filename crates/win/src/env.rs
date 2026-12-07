//! Clean environment for elevated modes (ADR 0003). The inherited environment comes from the caller and may be
//! poisoned (PATH entries in user folders, TEMP redirected, PSModulePath, COMPLUS_*). Elevated code replaces the whole
//! block with values taken from the OS.

use crate::wide::wz;
use std::path::Path;
use windows_sys::Win32::System::Environment::{
    FreeEnvironmentStringsW, GetEnvironmentStringsW, SetEnvironmentVariableW,
};

/// OS facts the clean environment is built from (gathered by [`gather`], or given by tests).
#[derive(Debug, Clone, Default)]
pub struct Facts {
    pub windows_dir: String,
    pub system_dir: String,
    pub program_files: String,
    pub program_files_x86: String,
    pub program_data: String,
    pub user_profile: Option<String>,
    pub computer_name: String,
    pub username: String,
    pub temp: String,
    pub processor_architecture: String,
    pub number_of_processors: String,
}

/// The clean variable set. Pure function, unit-tested with poisoned inputs.
pub fn clean_vars(f: &Facts) -> Vec<(String, String)> {
    let drive = f.windows_dir.get(..2).unwrap_or("C:").to_string();
    let sys = &f.system_dir;
    let mut v: Vec<(String, String)> = vec![
        ("SystemRoot".into(), f.windows_dir.clone()),
        ("windir".into(), f.windows_dir.clone()),
        ("SystemDrive".into(), drive),
        ("ComSpec".into(), format!("{sys}\\cmd.exe")),
        (
            "PATH".into(),
            format!(
                "{sys};{w};{sys}\\Wbem;{sys}\\WindowsPowerShell\\v1.0\\",
                w = f.windows_dir
            ),
        ),
        ("PATHEXT".into(), ".COM;.EXE;.BAT;.CMD".into()),
        ("TEMP".into(), f.temp.clone()),
        ("TMP".into(), f.temp.clone()),
        ("ProgramData".into(), f.program_data.clone()),
        ("ALLUSERSPROFILE".into(), f.program_data.clone()),
        ("ProgramFiles".into(), f.program_files.clone()),
        ("ProgramW6432".into(), f.program_files.clone()),
        ("ProgramFiles(x86)".into(), f.program_files_x86.clone()),
        (
            "CommonProgramFiles".into(),
            format!("{}\\Common Files", f.program_files),
        ),
        (
            "CommonProgramW6432".into(),
            format!("{}\\Common Files", f.program_files),
        ),
        (
            "CommonProgramFiles(x86)".into(),
            format!("{}\\Common Files", f.program_files_x86),
        ),
        ("OS".into(), "Windows_NT".into()),
        ("COMPUTERNAME".into(), f.computer_name.clone()),
        ("USERNAME".into(), f.username.clone()),
        ("PROCESSOR_ARCHITECTURE".into(), f.processor_architecture.clone()),
        ("NUMBER_OF_PROCESSORS".into(), f.number_of_processors.clone()),
    ];
    if let Some(p) = &f.user_profile {
        v.push(("USERPROFILE".into(), p.clone()));
        v.push(("APPDATA".into(), format!("{p}\\AppData\\Roaming")));
        v.push(("LOCALAPPDATA".into(), format!("{p}\\AppData\\Local")));
        if let Some((d, rest)) = p.split_at_checked(2) {
            v.push(("HOMEDRIVE".into(), d.into()));
            v.push(("HOMEPATH".into(), rest.into()));
        }
    }
    v.retain(|(_, val)| !val.is_empty());
    v
}

/// Reads the facts from the OS (never from the inherited environment, except values Windows itself sets per process
/// and that only change behaviour cosmetically: processor info).
pub fn gather(private_temp: &Path) -> Facts {
    use crate::{paths, reg, token};
    let pf = paths::program_files()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let pd = paths::program_data()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let profile = token::user_sid().and_then(|sid| {
        reg::get_string(
            reg::Root::LocalMachine,
            &format!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList\{sid}"),
            "ProfileImagePath",
        )
    });
    let windows_dir = paths::windows_dir().to_string_lossy().into_owned();
    let profile = profile.map(|p| expand_known(&p, &windows_dir));
    let computer = reg::get_string(
        reg::Root::LocalMachine,
        r"SYSTEM\CurrentControlSet\Control\ComputerName\ActiveComputerName",
        "ComputerName",
    )
    .unwrap_or_default();
    let username = token::session_user()
        .map(|u| u.rsplit('\\').next().unwrap_or("").to_string())
        .unwrap_or_default();
    Facts {
        system_dir: paths::system_dir().to_string_lossy().into_owned(),
        windows_dir,
        program_files_x86: format!("{}{}", pf, " (x86)"),
        program_files: pf,
        program_data: pd,
        user_profile: profile,
        computer_name: computer,
        username,
        temp: private_temp.to_string_lossy().into_owned(),
        processor_architecture: "AMD64".into(),
        number_of_processors: std::thread::available_parallelism()
            .map(|n| n.get().to_string())
            .unwrap_or("1".into()),
    }
}

/// ProfileImagePath is REG_EXPAND_SZ, normally `%SystemDrive%\Users\name`. Expand only `%SystemDrive%` from a trusted
/// value; any other variable is left alone (and the path then fails safely).
fn expand_known(p: &str, windows_dir: &str) -> String {
    p.replace("%SystemDrive%", windows_dir.get(..2).unwrap_or("C:"))
}

/// Replaces this process's whole environment with `vars`. Child processes inherit it.
pub fn apply(vars: &[(String, String)]) {
    for name in current_names() {
        let n = wz(&name);
        // SAFETY: NUL-terminated name; null value deletes it.
        unsafe { SetEnvironmentVariableW(n.as_ptr(), std::ptr::null()) };
    }
    for (k, v) in vars {
        let (k, v) = (wz(k), wz(v));
        // SAFETY: NUL-terminated strings.
        unsafe { SetEnvironmentVariableW(k.as_ptr(), v.as_ptr()) };
    }
}

fn current_names() -> Vec<String> {
    let mut out = Vec::new();
    // SAFETY: block is a sequence of NUL-terminated strings ending with an empty string; freed below.
    unsafe {
        let block = GetEnvironmentStringsW();
        if block.is_null() {
            return out;
        }
        let mut p = block;
        loop {
            let s = crate::wide::from_pcwstr(p);
            if s.is_empty() {
                break;
            }
            p = p.add(s.encode_utf16().count() + 1);
            // Entries like "=C:=C:\dir" (per-drive cwd) start with '='; keep those, they are not inherited config.
            if let Some(name) = s.split('=').next().filter(|n| !n.is_empty()) {
                out.push(name.to_string());
            }
        }
        FreeEnvironmentStringsW(block);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts() -> Facts {
        Facts {
            windows_dir: r"C:\Windows".into(),
            system_dir: r"C:\Windows\system32".into(),
            program_files: r"C:\Program Files".into(),
            program_files_x86: r"C:\Program Files (x86)".into(),
            program_data: r"C:\ProgramData".into(),
            user_profile: Some(r"C:\Users\tester".into()),
            computer_name: "PC".into(),
            username: "tester".into(),
            temp: r"C:\ProgramData\AppHub\temp".into(),
            processor_architecture: "AMD64".into(),
            number_of_processors: "8".into(),
        }
    }

    fn get<'a>(v: &'a [(String, String)], k: &str) -> Option<&'a str> {
        v.iter().find(|(n, _)| n == k).map(|(_, x)| x.as_str())
    }

    #[test]
    fn path_has_only_system_folders() {
        let v = clean_vars(&facts());
        let path = get(&v, "PATH").unwrap();
        for part in path.split(';') {
            assert!(part.starts_with(r"C:\Windows"), "unexpected PATH entry {part}");
        }
    }

    #[test]
    fn temp_is_private_admin_folder() {
        let v = clean_vars(&facts());
        assert_eq!(get(&v, "TEMP"), Some(r"C:\ProgramData\AppHub\temp"));
        assert_eq!(get(&v, "TMP"), Some(r"C:\ProgramData\AppHub\temp"));
    }

    #[test]
    fn poisoned_names_never_appear() {
        let v = clean_vars(&facts());
        for bad in [
            "PSModulePath",
            "COMPLUS_Version",
            "DOTNET_STARTUP_HOOKS",
            "PYTHONPATH",
            "RUSTFLAGS",
        ] {
            assert!(get(&v, bad).is_none(), "{bad} leaked");
        }
    }

    #[test]
    fn missing_profile_drops_user_vars() {
        let mut f = facts();
        f.user_profile = None;
        let v = clean_vars(&f);
        assert!(get(&v, "USERPROFILE").is_none());
        assert!(get(&v, "LOCALAPPDATA").is_none());
    }

    #[test]
    fn expand_only_system_drive() {
        assert_eq!(expand_known(r"%SystemDrive%\Users\a", r"D:\Windows"), r"D:\Users\a");
        assert_eq!(expand_known(r"%EVIL%\x", r"C:\Windows"), r"%EVIL%\x");
    }
}
