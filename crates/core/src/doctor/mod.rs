//! The Doctor: checks over what Marshell set up for each CLI, as pure functions over facts read elsewhere.

pub mod checks;
pub mod cli;
pub mod ext;
pub mod frontmatter;
pub mod instr_checks;
pub mod instr_text;
pub mod instructions;
pub mod library;
pub mod measure;
pub mod probe;
pub mod refnotes;
pub mod seen;
pub mod state;
pub mod usage;

pub use checks::{AgentFacts, FileState, RETENTION_OTHERS, display_name, issues, items};
pub use state::{CliRun, DoctorState, MeasureRun, PendingFix, RunFlags};
