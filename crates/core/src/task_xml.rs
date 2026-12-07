//! Task Scheduler XML for the two AppHub tasks (ADR 0004, 0007). Pure functions, unit-tested.

use std::path::Path;

/// Escapes text for XML element content and attribute values.
pub fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&apos;"),
            c if (c as u32) < 0x20 && c != '\t' => {}
            c => o.push(c),
        }
    }
    o
}

fn principal(user: &str) -> String {
    format!(
        "<Principals><Principal id=\"Author\"><UserId>{}</UserId><LogonType>InteractiveToken</LogonType>\
         <RunLevel>HighestAvailable</RunLevel></Principal></Principals>",
        esc(user)
    )
}

fn settings(multiple: &str, enabled: bool, priority: u8) -> String {
    format!(
        "<Settings><MultipleInstancesPolicy>{multiple}</MultipleInstancesPolicy>\
         <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries><StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>\
         <AllowHardTerminate>true</AllowHardTerminate><StartWhenAvailable>false</StartWhenAvailable>\
         <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>\
         <IdleSettings><StopOnIdleEnd>false</StopOnIdleEnd><RestartOnIdle>false</RestartOnIdle></IdleSettings>\
         <AllowStartOnDemand>true</AllowStartOnDemand><Enabled>{enabled}</Enabled><Hidden>false</Hidden>\
         <RunOnlyIfIdle>false</RunOnlyIfIdle><WakeToRun>false</WakeToRun><ExecutionTimeLimit>PT0S</ExecutionTimeLimit>\
         <Priority>{priority}</Priority></Settings>"
    )
}

fn exec(exe: &Path, args: &str) -> String {
    format!(
        "<Actions Context=\"Author\"><Exec><Command>\"{}\"</Command><Arguments>{}</Arguments></Exec></Actions>",
        esc(&exe.to_string_lossy()),
        esc(args)
    )
}

fn task(description: &str, triggers: &str, user: &str, settings: &str, actions: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-16\"?>\
         <Task version=\"1.4\" xmlns=\"http://schemas.microsoft.com/windows/2004/02/mit/task\">\
         <RegistrationInfo><Author>AppHub</Author><Description>{}</Description></RegistrationInfo>\
         {triggers}{}{settings}{actions}</Task>",
        esc(description),
        principal(user)
    )
}

/// "AppHub Admin": no trigger, started on demand by App Hub's window with one admin action token as `$(Arg0)`
/// (ADR 0011). Parallel instances are allowed (a Stop request reaches a running maintenance run).
pub fn admin(exe: &Path, user: &str) -> String {
    task(
        "Runs one App Hub admin action (maintenance, update blocks, startup entries, App Hub update) without a prompt.",
        "<Triggers/>",
        user,
        &settings("Parallel", true, 5),
        &exec(exe, "--admin $(Arg0)"),
    )
}

/// "AppHub Auto-run": right at sign-in of `user` (no delay, owner 2026-12-07; the run itself waits for the network),
/// one instance, no time limit.
pub fn auto(exe: &Path, user: &str, enabled: bool) -> String {
    let triggers = format!(
        "<Triggers><LogonTrigger><Enabled>true</Enabled><UserId>{}</UserId></LogonTrigger></Triggers>",
        esc(user)
    );
    task(
        "Runs the due App Hub maintenance steps after sign-in and shows what changed.",
        &triggers,
        user,
        &settings("IgnoreNew", enabled, 6),
        &exec(exe, "--auto"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn exe() -> PathBuf {
        PathBuf::from(r"C:\Program Files\AppHub\AppHub.exe")
    }

    #[test]
    fn admin_task_shape() {
        let x = admin(&exe(), r"PC\tester");
        assert!(x.contains("<Command>\"C:\\Program Files\\AppHub\\AppHub.exe\"</Command>"));
        assert!(x.contains("<Arguments>--admin $(Arg0)</Arguments>"));
        assert!(x.contains("<AllowStartOnDemand>true</AllowStartOnDemand>"));
        assert!(x.contains("<RunLevel>HighestAvailable</RunLevel>"));
        assert!(x.contains("<LogonType>InteractiveToken</LogonType>"));
        assert!(x.contains("<Triggers/>"));
        assert!(x.contains("<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>"));
    }

    #[test]
    fn auto_task_shape() {
        let x = auto(&exe(), r"PC\tester", false);
        assert!(x.contains("<LogonTrigger><Enabled>true</Enabled><UserId>PC\\tester</UserId></LogonTrigger>"));
        assert!(!x.contains("<Delay>"), "starts right at sign-in");
        assert!(x.contains("<Enabled>false</Enabled><Hidden>"));
        assert!(x.contains("<MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>"));
        assert!(x.contains("<Arguments>--auto</Arguments>"));
    }

    #[test]
    fn user_names_are_escaped() {
        let x = admin(&exe(), "PC\\a&b<c>\"d'");
        assert!(x.contains("PC\\a&amp;b&lt;c&gt;&quot;d&apos;"));
        assert!(!x.contains("a&b"));
        assert_eq!(esc("ok\u{1}\n"), "ok");
        assert_eq!(esc("สมชาย"), "สมชาย");
    }
}
