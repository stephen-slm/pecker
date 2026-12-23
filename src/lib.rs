pub mod cli;
pub mod diff;
pub mod domain;
pub mod error;
pub mod private_storage;
pub mod rounds;
pub mod session;
pub mod skills;
pub mod vcs;

use schemars::schema_for;

pub fn review_result_schema() -> schemars::schema::RootSchema {
    schema_for!(domain::ReviewResult)
}
