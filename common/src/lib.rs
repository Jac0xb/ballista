#![cfg_attr(not(any(test, feature = "proptest")), no_std)]

extern crate alloc;

pub mod instruction;
#[forbid(unsafe_code)]
pub mod guard;
#[forbid(unsafe_code)]
pub mod kernel;
#[forbid(unsafe_code)]
pub mod math;
pub mod template;
