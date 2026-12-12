//! Rustabile per Mac: finestra AppKit e audio di macOS (AVFoundation).
//! Playlist, coda, preferenze e lingue stanno in `nucleo`, comune alle versioni
//! GTK4 e Windows; le parti comuni delle finestre Mac in `rustbox`.

#[cfg(target_os = "macos")]
mod audio;
#[cfg(target_os = "macos")]
mod finestra;
#[cfg(target_os = "macos")]
mod vu;

#[cfg(target_os = "macos")]
fn main() {
    finestra::avvia();
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("rustabile-macos esiste solo per Mac: qui usa `cargo run -p rustabile`.");
}
