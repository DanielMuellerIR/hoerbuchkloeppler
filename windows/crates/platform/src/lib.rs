//! Dateiveröffentlichung und gekapselte Medienprozesse.

mod destination;
mod process;

pub use destination::{Destination, StagedFile};
pub use process::run;
