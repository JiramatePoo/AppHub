//! Runs the D7 queue round trip unelevated through the same code as the queue (verification aid):
//! `cargo run -p apphub-apps --example queue`
use apphub_apps::{Action, run_action};

fn main() {
    let w = |s: &str| s.to_string();
    let steps = [
        Action::Install {
            id: w("jqlang.jq"),
            source: w("winget"),
            version: None,
        },
        Action::Rollback {
            id: w("jqlang.jq"),
            source: w("winget"),
            version: w("1.8.1"),
        },
        Action::Install {
            id: w("sharkdp.fd"),
            source: w("winget"),
            version: None,
        },
        Action::Uninstall {
            id: w("sharkdp.fd"),
            source: w("winget"),
        },
    ];
    for a in &steps {
        println!("{a:?} => {:?}", run_action(a).0);
    }
}
