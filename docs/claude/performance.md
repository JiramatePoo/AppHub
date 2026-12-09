# Performance page: sources, units, gotchas

Map: `modules/performance/CLAUDE.md`. Decision: ADR 0013. Verified on the dev PC (Ryzen 9 9950X, RX 7900 XTX +
Radeon iGPU, Samsung 990 PRO NVMe; Windows 11 Home 26H2) on 2026-12-09 unless marked.

## Sources and units
| Value | Source | Unit / note |
|---|---|---|
| CPU usage | PDH `\Processor Information(_Total)\% Processor Utility`, `PDH_FMT_NOCAP100` | can pass 100 with boost: clamp; spans processor groups (>64 threads) |
| GPU usage | `\GPU Engine(*)\Utilization Percentage` | instance `pid_<pid>_luid_0x<hi>_0x<lo>_phys_<n>_eng_<k>_engtype_<t>`; sum over pids per engine, max engine per luid (Task Manager rule); ~370 instances here |
| GPU memory | `\GPU Adapter Memory(*)\Dedicated Usage`; total `KMTQAITYPE_GETSEGMENTSIZE` (3) | bytes |
| GPU temperature | D3DKMT `KMTQAITYPE_ADAPTERPERFDATA` (62) `Temperature` | deci-°C (410 = 41 °C, matches Task Manager); 0 = not reported; WDDM 2.4+ |
| GPU list | `D3DKMTEnumAdapters2` + `KMTQAITYPE_ADAPTERTYPE` (15) | skip `SoftwareDevice` (bit 2) and non-render adapters: Basic Render answers PERFDATA with 0xC000000D; `gpu::order` puts dedicated GPUs first (HybridDiscrete bit 4, not HybridIntegrated bit 5, most dedicated memory: no integrated flag exists on desktops, the dev PC's iGPU reports a 2 GB reservation) |
| Memory | `GlobalMemoryStatusEx` | in use = total − available |
| Memory modules | SMBIOS type 17 via `GetSystemFirmwareTable('RSMB')` (no admin), read once per visit | part number, type (0x22 DDR5), Configured Memory Speed in MT/s (the running speed; desktop RAM doesn't change it at run time); size 0x7FFF = Extended Size (MB) |
| Disk activity | `\PhysicalDisk(*)\% Idle Time`, `Disk Read/Write Bytes/sec` | instances `0 C:`; active = 100 − idle, clamped (idle > 100 reported elsewhere) |
| Disk temperature | `IOCTL_STORAGE_QUERY_PROPERTY` + `StorageDeviceTemperatureProperty` (52), handle access 0, no admin | °C; first `STORAGE_TEMPERATURE_INFO` at byte 24 (index 0 = NVMe composite); fallback NVMe health log 0x02 bytes 1-2 in K |
| CPU temperature (AMD) | helper: PawnIO `ioctl_read_smn` | Tctl SMN 0x59800 `(raw>>21)*0.125`, −49 if bit 19 or bits 17:16 = 11; CCD `0x59800+off+4i`, valid bit 11, `(raw&0x7FF)*0.125-49` |
| CPU temperature (else) | `\Thermal Zone Information(*)\High Precision Temperature` | tenths of K; 3010 = placeholder of Intel reference firmware |

## Gotchas
- `pdh.dll` is loaded at first use (`LoadLibraryExW` System32): windows-sys links through raw-dylib, so a direct call
  would make it a load-time import of the launcher. `/DELAYLOAD` with windows-link has crash reports (windows-rs #5442).
- Rate counters need two collections: the worker primes them 250 ms before its first snapshot (until the fix of
  2026-12-09 the page opened with "—", no bars and no disk rows for a second).
- The sensors lease is renewed with `admin::request_background` (task only). `admin::request` falls back to a UAC
  prompt when the task fails: never use it for anything repeated or not clicked by the user.
- Minimized window: `App::visible(false)` stops the worker (and the renewals); restored: started again.
- CPU cost: sampling is negligible (<16 ms per 10 s); painting dominates. Gliding bars kept frames at the display rate
  every second (2.2-2.5 s CPU per 10 s at 120 Hz): meters are set at once (measured 2026-12-09).
- RAM (measured 2026-12-09, release): launcher start unchanged by this page (4.0-4.1 MB private vs 4.0-4.3 MB before,
  `--measure`); on Performance 8.4-8.6 MB, flat over 60 s; back on another page ~7.9 MB, because pdh.dll and its
  counter data stay loaded for the session (`pdh::api` is a `OnceLock`). Measure the launcher with `last_page` set
  to Claude Code: `--measure` opens the last page.
- No ACPI thermal zone on this desktop: the counter set exists but has no instance ("instance not present").
- A standard user **can** create `Global\Access_PCI` (unelevated test passed), so it can be squatted; the helper then
  reports "another program holds the hardware lock".
- Never ask a drive's temperature on RAID (Intel RST/VMD: reported hang until a hard reset), USB (bridges stall on
  sleeping disks), Spaces or virtual buses, nor on hard disks (one spun down by its own timer still reports "on" to
  `GetDevicePowerState`). So laptops with Intel RST/VMD show no SSD temperature. SCSI/SAS includes Hyper-V and VMware
  virtual disks: the query is sent and simply fails there.
- Adapter handles are opened and closed every sample (driver resets invalidate them; an open handle might keep a
  hybrid laptop's dGPU awake: not verified, no laptop here).
- `ui-shots.ps1`: 900 ms shows this page's usage, `-WaitMs 2500` also the helper's CPU temperature. A `-Tag` value
  that starts with `-w` is taken as the `-WaitMs` parameter name (PowerShell prefix matching): use `_w`.
- Unverified: whether the admin private namespace is per session (a sampler of another Windows session might not see
  this session's "SelfUpdate"); a PawnIO call that hangs (driver bug) would hold `Global\Access_PCI` (synchronous
  IOCTLs have no timeout).
- The installed App Hub must know the `sensors` verb: a local build talking to an older installed copy shows
  "the admin task didn't answer" (the old helper refuses the token, exit 64).
- The dev PC's MSI firmware reports the module manufacturer as "Unknown" and a bogus Module Manufacturer ID (0x0600, also
  on empty slots): the brand comes from the part-number prefix (`F5-` = G.Skill, `sample::brand_from_part`). Dell/HP
  write JEDEC codes as hex ("80CE000080CE"): never shown, mapped for six makers (`sample::brand_from_jedec`). Size
  0xFFFF = installed, size unknown.
- PawnIO install: winget `namazso.PawnIO` (2.2.0 on 2026-12-09); its installer returns 3010 when a restart is needed.

Last verified: 2026-12-09
