mod bar;
mod config;
mod draw;
mod icons;
mod layout;
mod status;
mod theme;
mod wm;

use std::os::unix::process::CommandExt;
use std::process::Command;

fn main() {
    if let Some(arg) = std::env::args().nth(1) {
        match arg.as_str() {
            "-v" | "--version" => println!("vwm {}", env!("CARGO_PKG_VERSION")),
            _ => println!("vwm takes no options: start it from ~/.xinitrc with `exec vwm`."),
        }
        return;
    }
    match wm::Wm::new().and_then(|mut wm| wm.run()) {
        // Restart: re-exec whatever is on PATH now (the freshly installed binary).
        Ok(true) => {
            let mut args = std::env::args();
            let err = Command::new(args.next().unwrap_or_else(|| "vwm".into())).args(args).exec();
            eprintln!("vwm: restart failed: {err}");
            std::process::exit(1);
        }
        Ok(false) => {}
        Err(e) => {
            eprintln!("vwm: {e}");
            std::process::exit(1);
        }
    }
}
