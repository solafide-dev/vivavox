//! vivavox: the command-line / headless VivaVox program.

fn main() {
    if let Err(e) = vivavox::run_cli() {
        eprintln!("error: {e:#}");
        std::process::exit(1);
    }
}
