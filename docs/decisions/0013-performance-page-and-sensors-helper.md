# 0013. Performance page; CPU temperature through an elevated sensors helper and PawnIO

Date: 2026-12-09. Status: accepted (owner).

## Context
The owner wants a page with the usage and temperature of the CPU, GPU, memory and SSD. Usage and the GPU and drive
temperatures are readable with normal rights: PDH counters (the sources of Task Manager), D3DKMT
`KMTQAITYPE_ADAPTERPERFDATA` (GPU temperature, deci-°C) and `IOCTL_STORAGE_QUERY_PROPERTY` with
`StorageDeviceTemperatureProperty` on a drive handle opened with access 0 (all verified on the dev PC, 2026-12-09).

CPU temperature is not: Windows exposes it only through ACPI thermal zones, which the dev PC (Ryzen 9 9950X desktop)
doesn't have, and laptop firmware often fakes (Intel reference firmware answers a fixed 3010 = 27.85 °C). The
processor's own sensor needs a kernel driver. WinRing0, the old common one, is flagged by Microsoft Defender
(`VulnerableDriver:WinNT/Winring0`, CVE-2020-14979). LibreHardwareMonitor and Fan Control moved to **PawnIO**, a signed
driver that only runs signed Pawn modules; its device admits SYSTEM and Administrators only
(`D:P(A;;GA;;;SY)(A;;GA;;;BA)`). App Hub's window runs with normal rights and ADR 0003 rules out a service.

## Decision
- New page **Performance** (second, after Claude Code: owner, same day; first placed between Apps and Settings) in the user window, sampling once a second on a worker thread
  only while the page is shown. `pdh.dll` is loaded from System32 at first use (no load-time import: the launcher
  start doesn't pay for it).
- CPU temperature on AMD Zen (family 0x17 to 0x1A) comes from an **elevated sensors helper**: the page sends the new
  admin verb `sensors` (ADR 0011 rules: added, no arguments) through the no-prompt task every 20 s while shown. The
  first helper claims the admin mutex "Sensors", loads the embedded signed `AMDFamily17.bin` (PawnIO.Modules 0.2.12,
  SHA-256 pinned in a test) and writes `%ProgramData%\AppHub\run\sensors` every second (Tctl from SMN 0x59800, CCD
  registers per Linux k10temp, under the shared `Global\Access_PCI` mutex). Later helpers set the admin event
  "SensorsRenew" and exit; the sampler stops 45 s after the last renewal, at once when a self-update starts. Renewals
  write no answer file and no log lines.
- Other processors: the hottest ACPI thermal zone (`High Precision Temperature`) when one gives a real value; else
  "not available". Intel through PawnIO's IntelMSR module is left for later (no Intel PC to test).
- **PawnIO is never bundled or downloaded by App Hub.** When it is missing the page offers "Install PawnIO", which
  queues winget package `namazso.PawnIO` in the Apps queue (ADR 0009); its installer shows its own Windows prompt.
- Administrator Protection on: no helper (each request would be a UAC prompt); the page says why.
- Exe size gate raised from 1 MB to 1.25 MB (owner, 2026-12-09) in CI, the release workflow and PLAN C9.

## Consequences
- **Exposure:** a program running as the user can start the sensors helper (no prompt, ADR 0011); it can only keep it
  reading temperatures. The helper reads nothing user-writable and takes no input but the request id.
- **PawnIO itself** (installed by the owner per PC): any administrator process can use the driver; FACEIT's
  anti-cheat blocked older PawnIO builds; Memory Integrity or the vulnerable driver blocklist may stop it (the page
  then says "blocked").
- **Standard users can create `Global\Access_PCI`** (verified: an unelevated test created it), so a program could
  squat it with a hostile ACL; the helper then reports "another program holds the hardware lock". Accepted.
- **Licence:** `AMDFamily17.bin` is LGPL-2.1-or-later (PawnIO.Modules, (C) 2025 namazso). Its licence text and the
  complete source of release 0.2.12 (`PawnIO.Modules-0.2.12-source.zip`, hash pinned in a test) are kept in
  `modules/performance/assets/` and attached to every release with `THIRD-PARTY-NOTICES.md`; Settings > General links
  to the notices, since a self-update downloads only the exe (review 2026-12-09).
- RAM temperature is not offered: DDR5 SPD-hub sensors sit on SMBus, which needs PawnIO SMBus modules and writes
  (page select) that have corrupted SPD contents on some boards.
- Not verified here: whether the D3DKMT temperature query wakes a sleeping hybrid-laptop dGPU (handles are opened and
  closed each second to keep the risk low). Tctl and CCD decode verified on the dev PC after installing PawnIO
  (2026-12-09).

## Amendment 2026-12-09 (review, 5 reviewer agents)
- The page renews through `admin::request_background`: task only, never a UAC prompt (a missing or disabled task, or
  another Windows user, made it prompt every 20 s); a failed request ends the renewals for that visit.
- A renewing helper sets "SensorsRenew" before trying to claim "Sensors"; an expiring sampler lets go of its claim,
  then checks the event and claims again, so a renewal at that moment isn't lost. It also checks "SelfUpdate" before
  loading PawnIO.
- PawnIO's device missing while its service key exists = "isn't running (restart, or blocked)", not "Install PawnIO".
- Failure states are logged only when the answer in `run\sensors` changes.
- The page pauses (no counters, no renewals) while the window is minimized (`App::visible`).
- Install and uninstall stop a running sampler like any other copy (it has no window, so after their 5 s wait);
  a sampler stopped while it holds `Global\Access_PCI` leaves it abandoned, which the other tools treat as acquired.

Sources: learn.microsoft.com D3DKMT_ADAPTER_PERFDATA, STORAGE_TEMPERATURE_DATA_DESCRIPTOR, "Working with NVMe drives";
support.microsoft.com WinRing0 Defender alert; github.com/namazso/PawnIO (pawnio_um.h, PawnIO.inf.in),
namazso/PawnIO.Modules (AMDFamily17.p, release 0.2.12), LibreHardwareMonitor Amd17Cpu.cs, Linux
drivers/hwmon/k10temp.c; devblogs.microsoft.com/directx/gpus-in-the-task-manager (busiest-engine rule).
