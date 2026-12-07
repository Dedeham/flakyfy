//! Discover Weekly with I/O: each account's list, history and last build (`store`), and the
//! sources a list is made from. The rules are `flakyfy_core::radio::discover_weekly`.

pub mod deezer_source;
pub mod health;
pub mod store;
pub mod trash;
pub mod weekly;

pub use store::{AccountState, DiscoverStore, Pick};
pub use weekly::DiscoverWeekly;
