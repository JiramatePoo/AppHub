//! Turns one startup entry on or off through the same code as the button (verification aid):
//! `cargo run -p apphub-startup --example toggle -- <name> on|off`
fn main() {
    let name = std::env::args().nth(1).expect("entry name");
    let on = std::env::args().nth(2).as_deref() == Some("on");
    let e = apphub_startup::list()
        .into_iter()
        .find(|e| e.name == name)
        .expect("no such entry");
    println!("before: {:?}", e.enabled);
    println!("{:?}", apphub_startup::set(&e, on));
    let after = apphub_startup::list()
        .into_iter()
        .find(|e| e.name == name)
        .map(|e| e.enabled);
    println!("after: {after:?}");
}
