//! Command for the Pi: identifies the screen and draws finished pictures.

#[cfg(target_os = "linux")]
mod linux;

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    linux::main()
}

#[cfg(not(target_os = "linux"))]
fn main() -> std::process::ExitCode {
    eprintln!("frame-pi: this command only runs on the Raspberry Pi");
    std::process::ExitCode::FAILURE
}
