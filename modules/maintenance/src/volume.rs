//! Sets the default output device volume to the target (D6 = 10 %). Mute is left as is.

use apphub_engine::{Lock, Needs, Skip, Step, StepCtx, StepResult};
use apphub_win::{system, tasks::Com};

pub struct Volume {
    pub target: u8,
}

impl Step for Volume {
    fn id(&self) -> &'static str {
        "volume"
    }
    fn title(&self) -> String {
        "Volume".into()
    }
    fn needs(&self) -> Needs {
        Needs::default()
    }
    fn locks(&self) -> &[Lock] {
        &[Lock::Audio]
    }
    fn run(&self, ctx: &StepCtx) -> StepResult {
        let _com = Com::init_mta();
        let want = self.target.min(100);
        let (now, muted) = match system::volume() {
            Ok(v) => v,
            Err(e) => return StepResult::skipped(Skip::NotApplicable(format!("No audio output device found ({e})."))),
        };
        let pct = (now * 100.0).round() as u8;
        let mute = if muted { " Sound is muted (left that way)." } else { "" };
        if pct == want {
            return StepResult::ok(format!("Already {want}%.{mute}"));
        }
        if ctx.dry_run() {
            return StepResult::ok(format!("Would set {want}% (now {pct}%).{mute}"));
        }
        if let Err(e) = system::set_volume(want as f32 / 100.0) {
            return StepResult::failed(format!("Couldn't set the volume ({e})."));
        }
        let after = system::volume().map(|(v, _)| (v * 100.0).round() as u8).unwrap_or(255);
        if after != want {
            return StepResult::warn(format!("Tried {want}%, but volume reads {after}%."));
        }
        StepResult::ok(format!("Set to {want}% (was {pct}%).{mute}")).with_change(format!("Volume {pct}% → {want}%"))
    }
}
