//! Shows the Performance page in a tall plain window (every row visible) to check its layout and values:
//! `cargo run -p apphub-performance --example page_window`. The CPU temperature asks the installed App Hub's
//! sensors helper, like the real page.
use apphub_performance::PerformancePage;
use apphub_ui::{App, Ctx, Node, RunOptions, Show, Waker};

struct A(PerformancePage);

impl App for A {
    fn title(&self) -> String {
        "performance probe".into()
    }
    fn content(&self) -> Vec<Node> {
        self.0.nodes()
    }
    fn action(&mut self, _id: u32, _ctx: &mut Ctx) {}
    fn started(&mut self, w: Waker) {
        self.0.start(w);
    }
    fn wake(&mut self, _ctx: &mut Ctx) {
        self.0.wake();
    }
}

fn main() {
    apphub_ui::run(
        Box::new(A(PerformancePage::new())),
        RunOptions {
            class: "PerformanceProbe",
            size: (900, 1000),
            show: Show::Normal,
            measure: None,
        },
    );
}
