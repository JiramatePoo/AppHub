# Launcher: gotchas and verified behaviour

## Verified on the dev PC (2026-12-07, Windows Terminal 1.25.3131)
- `wt.exe -d "<dir>" "<exe>"` through ShellExecute lands in the right folder for `Edge [x] a;b & c's` (with `\;`),
  a long Thai name, an emoji name and `C:\` (passed as `C:\.`). Test method: run `cmd.exe /u /c "cd > file"` instead
  of claude.exe and compare (UTF-16 output; plain `cmd /c` writes Thai in the OEM code page as `?`).
- PowerShell `Start-Process -WorkingDirectory` reads `[x]` as a wildcard: use `System.Diagnostics.ProcessStartInfo`
  in test scripts.

## Icons
- First (cold) icon scan of a 37k-`.meta` Unity project looked hung: every file open costs an antivirus scan. Fix:
  open only texture `.meta` files (8k of 37k there) and only their first 1 KB; cold scan then 0.5 s for 19 tiles.
- GDI+ decoding works on the worker thread; GDI+ is never shut down (`std::mem::forget`) because a worker may still be
  inside a GDI+ call when the window closes.
- GDI draws emoji in monochrome (no color fonts in GDI): accepted.

## Testing the UI
- Never screenshot with `CopyFromScreen`: the window may be covered and the capture then shows the user's screen.
  Use `PrintWindow(hwnd, hdc, 2)` (renders only that window); `tools/ui-shots.ps1` does this for every nav page.
- Debug builds honour `APPHUB_TEST_DPI=144` to lay out as at 150 % without changing system scaling.

Last verified: 2026-12-07
