#![windows_subsystem = "windows"]

mod autostart;
mod config;
mod engine;
mod picker;

fn main() {
    engine::run();
}
