//! Every user-visible name lives here, so a rename is one edit.
//! The frontend gets these through `src/generated/constants.ts`.

pub const APP_NAME: &str = "StackADE";
pub const CLI_BIN: &str = "stade";
pub const HOOK_BIN: &str = "stackade-hook";
pub const HOST_BIN: &str = "stackade-host";
pub const HOME_DIR_NAME: &str = ".stackade";
/// A dev build's home when `STACKADE_HOME` is unset, so it never shares an installed StackADE's.
pub const DEV_HOME_DIR_NAME: &str = ".stackade-dev";
pub const ENV_PREFIX: &str = "STACKADE_";
pub const WS_SUBPROTOCOL: &str = "stackade.v1";
pub const TOKEN_SUBPROTOCOL_PREFIX: &str = "token.";

/// `env_var("TAB_ID")` -> `"STACKADE_TAB_ID"`.
pub fn env_var(name: &str) -> String {
    format!("{ENV_PREFIX}{name}")
}
