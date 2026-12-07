//! Shows the Maintenance page in a plain window to check its layout (debugging aid; buttons send admin requests to
//! the installed App Hub): `cargo run -p apphub-maintenance --example settings_window`.
use apphub_maintenance::page::Page;
use apphub_ui::{App, Ctx, Node, RunOptions, Show, Waker};

struct A(Page);

impl App for A {
    fn title(&self) -> String {
        "maintenance settings probe".into()
    }
    fn content(&self) -> Vec<Node> {
        self.0.nodes()
    }
    fn action(&mut self, id: u32, ctx: &mut Ctx) {
        self.0.action(id, ctx);
    }
    fn started(&mut self, w: Waker) {
        self.0.set_waker(w);
    }
    fn wake(&mut self, _ctx: &mut Ctx) {
        self.0.wake();
    }
}

fn main() {
    let _com = apphub_win::tasks::Com::init();
    let mut p = Page::new();
    p.load();
    apphub_ui::run(
        Box::new(A(p)),
        RunOptions {
            class: "MaintSettingsProbe",
            size: (900, 1400),
            show: Show::Normal,
            measure: None,
        },
    );
}
