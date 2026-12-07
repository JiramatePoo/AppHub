//! Builds the Home page data outside the window (debugging aid): `cargo run -p apphub-home --example home_probe`.
fn main() {
    let _com = apphub_win::tasks::Com::init();
    let mut h = apphub_home::HomePage::new();
    h.refresh();
    for n in h.nodes() {
        println!("{n:?}");
    }
}
