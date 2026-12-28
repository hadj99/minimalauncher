fn main() {
    if let Err(error) = minimalauncher::app::run_desktop() {
        eprintln!("Mini Launcher: {error}");
        std::process::exit(1);
    }
}
