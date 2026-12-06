//! The crate's integration tests, as one binary so a change links it once.

#[global_allocator]
static ALLOC: assert_no_alloc::AllocDisabler = assert_no_alloc::AllocDisabler;

mod formats;
mod js;
