//! Shows the Home nodes in a bare window (debugging aid): `cargo run -p apphub-home --example home_window`.
use apphub_ui::{App, Ctx, Node, RunOptions, Show};

struct A(Vec<Node>);

impl App for A {
    fn title(&self) -> String {
        "home window probe".into()
    }
    fn content(&self) -> Vec<Node> {
        self.0.clone()
    }
    fn action(&mut self, _id: u32, _ctx: &mut Ctx) {}
}

fn main() {
    let _com = apphub_win::tasks::Com::init();
    let mut h = apphub_home::HomePage::new();
    h.refresh();
    let skip: usize = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
    let nodes: Vec<Node> = h.nodes().into_iter().skip(skip).collect();
    eprintln!("showing {} nodes", nodes.len());
    let measure = Some(std::env::temp_dir().join("home_probe_measure.txt"));
    apphub_ui::run(
        Box::new(A(nodes)),
        RunOptions {
            class: "HomeProbe",
            size: (900, 600),
            show: Show::Normal,
            measure,
        },
    );
    eprintln!("window closed normally");
}
