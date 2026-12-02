#[cfg(debug_assertions)]
#[global_allocator]
static ALLOC: assert_no_alloc::AllocDisabler = assert_no_alloc::AllocDisabler;

fn main() {
    let project = std::env::args().skip(1).map(std::path::PathBuf::from).find(|p| p.extension().is_some_and(|e| e == daw_core::file::EXTENSION));
    daw_ui::run(daw_ui::Options { project });
}
