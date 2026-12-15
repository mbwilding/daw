//! The crate's integration tests, as one binary so a change links it once.

#[global_allocator]
static ALLOC: assert_no_alloc::AllocDisabler = assert_no_alloc::AllocDisabler;

mod builtins;
mod channels;
mod golden;
mod lanes;
mod plugins;
mod rpp;
mod sends;
mod stretch;
mod tracks;
