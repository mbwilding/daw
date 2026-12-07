//! The crate's integration tests, as one binary so a change links it once.

#[global_allocator]
static ALLOC: assert_no_alloc::AllocDisabler = assert_no_alloc::AllocDisabler;

mod builtins;
mod cab_irs;
mod channels;
mod golden;
mod lanes;
mod plugins;
mod reaper;
mod sends;
mod stretch;
mod tracks;
