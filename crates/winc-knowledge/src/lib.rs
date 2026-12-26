//! 研发工作日志与项目知识，存储在本机独立目录。

mod article;
pub mod curation;
mod model;
mod project;
mod report;
#[cfg(test)]
mod review_tests;
pub mod schedule;
pub mod smart;
pub mod sources;
mod store;
#[cfg(test)]
mod tests;
pub mod work;

pub use model::*;
pub use project::{git_aliases, normalize_remote};
pub use schedule::*;
pub use store::Store;
pub use work::*;
