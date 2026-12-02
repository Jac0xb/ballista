#[cfg(not(feature = "spec-api"))]
mod execute;
#[cfg(feature = "spec-api")]
pub mod execute;

#[forbid(unsafe_code)]
#[cfg(not(feature = "spec-api"))]
pub(crate) mod fee;
#[forbid(unsafe_code)]
#[cfg(feature = "spec-api")]
pub mod fee;

#[forbid(unsafe_code)]
#[cfg(not(feature = "spec-api"))]
pub(crate) mod grant;
#[forbid(unsafe_code)]
#[cfg(feature = "spec-api")]
pub mod grant;

#[forbid(unsafe_code)]
#[cfg(not(feature = "spec-api"))]
mod guard;
#[forbid(unsafe_code)]
#[cfg(feature = "spec-api")]
pub mod guard;

#[cfg(not(feature = "spec-api"))]
mod introspect;
#[cfg(feature = "spec-api")]
pub mod introspect;

#[forbid(unsafe_code)]
#[cfg(not(feature = "spec-api"))]
mod math;
#[forbid(unsafe_code)]
#[cfg(feature = "spec-api")]
pub mod math;

#[forbid(unsafe_code)]
#[cfg(not(feature = "spec-api"))]
mod trailer;
#[forbid(unsafe_code)]
#[cfg(feature = "spec-api")]
pub mod trailer;

#[cfg(test)]
pub(crate) use execute::tests_support;
pub use execute::{run, RunOrigin};
