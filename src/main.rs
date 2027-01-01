#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod aim;
mod app;
mod clean;
mod clips;
mod dsp;
mod eq;
mod events;
mod feed;
mod games;
mod lab;
mod mixer;
mod presets;
mod settings;
mod studio;
mod tune;
mod update;

/// Three mixer faders on a black tile.
fn icon() -> eframe::egui::IconData {
    const SIZE: i32 = 64;
    let mut rgba = Vec::with_capacity((SIZE * SIZE * 4) as usize);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let corner = |v: i32| (12 - v).max(v - (SIZE - 13)).max(0);
            let inside = corner(x).pow(2) + corner(y).pow(2) <= 144;
            let knob = [(16, 40), (32, 22), (48, 32)].iter().any(|(cx, cy)| (x - cx).pow(2) + (y - cy).pow(2) <= 36);
            let track = [16, 32, 48].iter().any(|cx| (x - cx).abs() <= 1) && (12..=52).contains(&y);
            rgba.extend(match (inside, knob, track) {
                (false, ..) => [0, 0, 0, 0],
                (_, true, _) => [244, 243, 240, 255],
                (_, _, true) => [120, 120, 120, 255],
                _ => [16, 16, 17, 255],
            });
        }
    }
    eframe::egui::IconData { rgba, width: SIZE as u32, height: SIZE as u32 }
}

/// Wait for another RustleMix to end, for at most `limit` milliseconds.
fn wait_for(pid: u32, limit: u32) {
    use windows::Win32::System::Threading::*;
    unsafe {
        if let Ok(process) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            WaitForSingleObject(process, limit);
        }
    }
}

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("--repair") => {
            app::repair();
            return Ok(());
        }
        Some("--guard") => {
            if let Some(pid) = args.get(2).and_then(|p| p.parse().ok()) {
                wait_for(pid, windows::Win32::System::Threading::INFINITE);
                app::repair();
            }
            return Ok(());
        }
        // An update just put this version in place of the one that is closing.
        Some("--after") => {
            if let Some(pid) = args.get(2).and_then(|p| p.parse().ok()) {
                wait_for(pid, 30_000);
                // Let the old version's guard finish before the sound moves again.
                std::thread::sleep(std::time::Duration::from_secs(1));
            }
        }
        _ => {}
    }
    update::tidy();
    // Used when Windows starts the app, so it never pops up over a game.
    let quiet = std::env::args().any(|a| a == "--background");
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([1180.0, 860.0])
            .with_min_inner_size([1020.0, 580.0])
            .with_active(!quiet)
            .with_icon(icon()),
        ..Default::default()
    };
    eframe::run_native("RustleMix", options, Box::new(move |cc| {
        if quiet {
            cc.egui_ctx.send_viewport_cmd(eframe::egui::ViewportCommand::Minimized(true));
        }
        Ok(Box::new(app::App::new(&cc.egui_ctx)))
    }))
}
