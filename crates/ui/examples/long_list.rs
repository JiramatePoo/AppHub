//! Stress check for long app lists: 400 `Node::Entry` rows with real exe icons from System32 and buttons.
//! Run: `cargo run -p apphub-ui --example long_list` (debug: `APPHUB_FRAME_STATS=<file>` logs each paint in µs).

use apphub_ui::{App, Ctx, Node, RunOptions, Show, Tile, run};

struct Long {
    exes: Vec<String>,
}

impl App for Long {
    fn title(&self) -> String {
        "Long list".into()
    }

    fn content(&self) -> Vec<Node> {
        let mut v = vec![Node::Segmented {
            items: vec![(1, "Search".into()), (2, "Installed".into()), (3, "App sets".into())],
            selected: 2,
        }];
        v.push(Node::Tiles(vec![Tile {
            id: 7,
            label: "Menu".into(),
            letter: "M".into(),
            image: None,
        }]));
        for i in 0..400u32 {
            let exe = &self.exes[i as usize % self.exes.len().max(1)];
            v.push(Node::Entry {
                title: format!("Application number {i} with a fairly long name"),
                detail: format!("{exe} · 1.2.{i} · winget"),
                icon: Some(exe.clone()),
                muted: i % 7 == 0,
                buttons: vec![
                    (100 + i, "Uninstall".into(), true),
                    (1000 + i, "Roll back...".into(), true),
                ],
            });
        }
        v
    }

    fn context_menu(&self, _tile: u32) -> Vec<(u32, String)> {
        vec![(1, "Continue last session".into()), (2, "Open folder".into())]
    }

    fn action(&mut self, _id: u32, _ctx: &mut Ctx) {}
}

fn main() {
    let sys = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let exes: Vec<String> = std::fs::read_dir(format!(r"{sys}\System32"))
        .map(|d| {
            d.filter_map(|e| e.ok())
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("exe")))
                .take(400)
                .map(|p| p.to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    std::process::exit(run(
        Box::new(Long { exes }),
        RunOptions {
            class: "AppHubLongList",
            size: (920, 600),
            show: Show::Normal,
            measure: None,
        },
    ));
}
