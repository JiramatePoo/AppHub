//! Times each stage of the Unity icon lookup for one folder: `cargo run --release --example icon_probe -- <folder>`.
fn main() {
    let dir = std::path::PathBuf::from(std::env::args().nth(1).expect("folder"));
    let t = std::time::Instant::now();
    let project = apphub_launcher::unity::find_project(&dir);
    println!("find_project: {:?} in {:?}", project, t.elapsed());
    let Some(project) = project else { return };
    let t = std::time::Instant::now();
    let guid = apphub_launcher::unity::project_icon_guid(&project);
    println!("guid: {:?} in {:?}", guid, t.elapsed());
    let Some(guid) = guid else { return };
    let t = std::time::Instant::now();
    let file = apphub_launcher::unity::find_asset_by_guid(&project, &guid);
    println!("asset: {:?} in {:?}", file, t.elapsed());
    let Some(file) = file else { return };
    apphub_ui::image::start_gdiplus();
    let h = std::thread::spawn(move || {
        let t = std::time::Instant::now();
        let img = apphub_ui::image::tile_from_file(&file);
        println!("decode on worker: {:?} in {:?}", img.map(|i| i.size), t.elapsed());
    });
    h.join().unwrap();
}
