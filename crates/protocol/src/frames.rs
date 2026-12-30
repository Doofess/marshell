//! Opcodes for the binary frames on `/v1/pty/{tab}`. All integers are big-endian.

/// Server -> client: `[OUTPUT][seq u64][bytes]`. `seq` is the byte offset of the first byte.
pub const OUTPUT: u8 = 0x01;
/// Server -> client: `[EXIT][code i32]`. Sent after all output has been sent.
pub const EXIT: u8 = 0x02;
/// Server -> client: `[RESET][seq u64][screen bytes]`. The client clears its terminal, writes the
/// screen, and continues the live stream from `seq`.
pub const RESET: u8 = 0x03;
/// Server -> client: `[LIVE][seq u64][cols u16][rows u16]`, the size once or twice. Sent after every Resume, before any
/// output: output before `seq` was written before this renderer attached (a replay), so the renderer doesn't answer queries
/// in it. The sizes are those the terminal got after that output, as in SIZE: a renderer takes them once it has written it,
/// then its own size, or stays at the last one when it has none of its own yet (#745, #751).
pub const LIVE: u8 = 0x04;
/// Server -> client: `[SIZE][cols u16][rows u16]`, the size once or twice. The output after this frame was written for this
/// size (#745), so the renderer takes it before it writes that output, tells nobody, and goes back to its own size once it
/// has written all output before LIVE's `seq`. A second size means that the terminal was shorter than both before and after
/// for a moment, with no output: the renderer takes the first one, that shorter one, then the second (#751). Sent before the
/// first replayed OUTPUT after a Resume, wherever the size changed in the replay, and before every RESET, whose screen has
/// this size. Live output gets none.
pub const SIZE: u8 = 0x05;
/// Server -> client: `[PROCESS][generation u64][ended u8]`. Which process this connection reached: the number the tab's row
/// gives it (`SessionInfo::generation`), and 1 when it has already ended, else 0. A tab keeps its id over a Restart and a
/// Resume, so only this tells a renderer whether it is back at the process it was at (#771). Sent after every Resume, before
/// LIVE. Generations stay below 2^53, so a JavaScript number holds one exactly.
pub const PROCESS: u8 = 0x06;
/// Client -> server: `[INPUT][bytes]`.
pub const INPUT: u8 = 0x10;
/// Client -> server: `[RESIZE][json Resize]`.
pub const RESIZE: u8 = 0x11;
/// Client -> server: `[ACK][processed_up_to u64]`. The renderer has fully processed output before this offset.
pub const ACK: u8 = 0x12;
/// Client -> server: `[RESUME][from u64]`. First frame after connecting; 0 on a fresh terminal.
pub const RESUME: u8 = 0x13;
