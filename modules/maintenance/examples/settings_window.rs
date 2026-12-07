//! Shows the Maintenance page (with Settings) in a normal-rights window to check its layout (debugging aid; changes
//! fail to save without admin rights): `cargo run -p apphub-maintenance --example settings_window`.
use apphub_maintenance::page::{self, Page};
use apphub_ui::{App, Ctx, Node, RunOptions, Show};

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
}

fn main() {
    let _com = apphub_win::tasks::Com::init();
    let p = Page::new(page::load_config(), false);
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
