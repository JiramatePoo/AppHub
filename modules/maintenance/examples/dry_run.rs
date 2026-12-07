//! Runs every maintenance step as a dry run and prints the results (compare with `maintenance.ps1 -DryRun`).
//! `cargo run --release -p apphub-maintenance --example dry_run`
use apphub_engine::{Engine, Event};

fn main() {
    let steps = apphub_maintenance::all_steps(&apphub_maintenance::Config::default());
    let t = std::time::Instant::now();
    let h = Engine::start(steps, true).expect("valid plan");
    for e in h.events.iter() {
        match e {
            Event::Started { id } => println!("{:>6.1}s start  {id}", t.elapsed().as_secs_f32()),
            Event::Finished { id, result, elapsed } => println!(
                "{:>6.1}s finish {id} [{}] ({:.1}s) {}",
                t.elapsed().as_secs_f32(),
                result.status.word(),
                elapsed.as_secs_f32(),
                result.summary
            ),
            Event::Done => break,
            _ => {}
        }
    }
}
