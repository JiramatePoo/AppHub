# crates/engine: step scheduler

Docs/PLAN.md C4.2. Pure Rust (no Win32), fully unit-tested.

## Files
- `lib.rs`: `Step` trait (`id`, `title`, `needs`, `locks`, `after`, `run`, `killable`), `Lock`, `Needs`,
  `StepResult` (+ `Status`, `Skip`, builders `with_change/with_restart/with_freed`), `StepCtx` (progress, log, cancel,
  dry run), `Cancel`.
- `run.rs`: `Engine::validate` (unique ids, no `after` cycles), `Engine::start` / `start_with` (a `Cancel` made
  earlier, so a runner can be stopped before the engine starts) (coordinator thread; each step on its
  own thread once its `after` steps finished and its locks are free; list order breaks ties), `run_blocking`, `Event`.
- `due.rs`: `is_due(last, interval_hours, now)` with tolerance (a quarter, at most 4 h) and clock-change rules (wrong clock = last run > max(interval, 24 h) ahead; saturating math); `next_due` (same rule, for "next run" text); `DEFAULT_INTERVAL_HOURS` = 8 (per-step intervals are Maintenance settings).
- `history.rs`: run records (`.run` text files, escaped TSV; `esc`/`unesc` public), save with keep-newest-N, load
  recent, summaries.

## Invariants
- `after` ids not in the current run count as finished (a step that is not due does not block others).
- Cancel: pending steps never start; killable steps should return `StepResult::cancelled()` when they see it;
  `killable() == false` steps (installs, DISM) run to the end.
- Release builds abort on panic: steps return `failed`, never panic (debug/test builds catch and report).
- History is written by elevated code into an admin-owned folder; readers treat unknown statuses as failed.

Last verified: 2026-12-08
