#[path = "../../crates/beambench-api/command_codegen.rs"]
mod command_codegen;
fn main() {
    command_codegen::generate(false);
    tauri_build::build()
}
