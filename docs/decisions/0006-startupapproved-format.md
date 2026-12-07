# 0006. Use the undocumented StartupApproved values for startup on/off

Date: 2026-12-07. Status: obsolete (Startup apps removed 2026-12-07; kept for the record) (risk accepted).

## Context
Settings > Apps > Startup and Task Manager turn Run-key and Startup-folder entries on and off through
`HKCU|HKLM\...\Explorer\StartupApproved\...` binary values. The format is not documented. Deleting Run entries instead would lose them and
disagree with what Settings shows.

## Decision
AppHub flips only the enabled/disabled marker in those values, never deletes the Run entry, treats a missing value as enabled, and verifies its
reading and writing against Settings on the target PC before writes are enabled (Step 10). Logon scheduled tasks use the documented Task
Scheduler API instead.

## Consequences
- If a Windows update changes the format, AppHub detects the unknown value and falls back to opening `ms-settings:startupapps`.
- Machine-wide (HKLM) entries change only in the admin window.
