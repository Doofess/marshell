use stackade_protocol::api::Resize;
use stackade_protocol::frames as op;

pub fn encode_output(seq: u64, bytes: &[u8]) -> Vec<u8> {
    let mut f = Vec::with_capacity(9 + bytes.len());
    f.push(op::OUTPUT);
    f.extend_from_slice(&seq.to_be_bytes());
    f.extend_from_slice(bytes);
    f
}

pub fn encode_reset(seq: u64, screen: &[u8]) -> Vec<u8> {
    let mut f = encode_output(seq, screen);
    f[0] = op::RESET;
    f
}

/// Where live output starts, and the sizes between it and the output before it, the last of them the one it starts with.
/// Output before `seq` is a replay.
pub fn encode_live(seq: u64, sizes: &[Resize]) -> Vec<u8> {
    let mut f = vec![op::LIVE];
    f.extend_from_slice(&seq.to_be_bytes());
    push_sizes(&mut f, sizes);
    f
}

/// The sizes to take, in turn, before the output after this frame, the last of them the one it was written for.
pub fn encode_size(sizes: &[Resize]) -> Vec<u8> {
    let mut f = vec![op::SIZE];
    push_sizes(&mut f, sizes);
    f
}

/// Which process the connection reached, by the number its tab's row gives it, and whether it has ended.
pub fn encode_process(generation: u64, ended: bool) -> Vec<u8> {
    let mut f = vec![op::PROCESS];
    f.extend_from_slice(&generation.to_be_bytes());
    f.push(u8::from(ended));
    f
}

fn push_sizes(f: &mut Vec<u8>, sizes: &[Resize]) {
    for size in sizes {
        f.extend_from_slice(&size.cols.to_be_bytes());
        f.extend_from_slice(&size.rows.to_be_bytes());
    }
}

pub fn encode_exit(code: i32) -> Vec<u8> {
    let mut f = vec![op::EXIT];
    f.extend_from_slice(&code.to_be_bytes());
    f
}

#[derive(Debug, PartialEq)]
pub enum ClientFrame {
    Input(Vec<u8>),
    Resize(Resize),
    Ack(u64),
    Resume(u64),
}

/// Unknown or malformed frames return None and are ignored.
pub fn decode_client(frame: &[u8]) -> Option<ClientFrame> {
    let (&kind, rest) = frame.split_first()?;
    let u64_arg = |r: &[u8]| -> Option<u64> { Some(u64::from_be_bytes(r.get(..8)?.try_into().ok()?)) };
    match kind {
        op::INPUT => Some(ClientFrame::Input(rest.to_vec())),
        op::RESIZE => serde_json::from_slice(rest).ok().map(ClientFrame::Resize),
        op::ACK => u64_arg(rest).map(ClientFrame::Ack),
        op::RESUME => u64_arg(rest).map(ClientFrame::Resume),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_layout() {
        assert_eq!(encode_output(258, b"hi"), vec![1, 0, 0, 0, 0, 0, 0, 1, 2, b'h', b'i']);
    }

    #[test]
    fn live_layout() {
        let sizes = [Resize { cols: 183, rows: 9 }, Resize { cols: 183, rows: 49 }];
        assert_eq!(
            encode_live(258, &sizes[1..]),
            vec![4, 0, 0, 0, 0, 0, 0, 1, 2, 0, 183, 0, 49]
        );
        assert_eq!(
            encode_live(258, &sizes),
            vec![4, 0, 0, 0, 0, 0, 0, 1, 2, 0, 183, 0, 9, 0, 183, 0, 49]
        );
    }

    #[test]
    fn size_layout() {
        let sizes = [Resize { cols: 90, rows: 9 }, Resize { cols: 258, rows: 49 }];
        assert_eq!(encode_size(&sizes[1..]), vec![5, 1, 2, 0, 49]);
        assert_eq!(encode_size(&sizes), vec![5, 0, 90, 0, 9, 1, 2, 0, 49]);
    }

    #[test]
    fn process_layout() {
        assert_eq!(encode_process(258, false), vec![6, 0, 0, 0, 0, 0, 0, 1, 2, 0]);
        assert_eq!(encode_process(258, true), vec![6, 0, 0, 0, 0, 0, 0, 1, 2, 1]);
    }

    #[test]
    fn exit_is_signed() {
        assert_eq!(encode_exit(-1), vec![2, 0xff, 0xff, 0xff, 0xff]);
    }

    #[test]
    fn decodes_client_frames() {
        assert_eq!(decode_client(&[0x10, b'a']), Some(ClientFrame::Input(b"a".to_vec())));
        assert_eq!(
            decode_client(&[0x12, 0, 0, 0, 0, 0, 0, 0, 7]),
            Some(ClientFrame::Ack(7))
        );
        assert_eq!(
            decode_client(&[0x13, 0, 0, 0, 0, 0, 0, 1, 0]),
            Some(ClientFrame::Resume(256))
        );
        let mut resize = vec![0x11];
        resize.extend_from_slice(br#"{"cols":120,"rows":40}"#);
        assert_eq!(
            decode_client(&resize),
            Some(ClientFrame::Resize(Resize { cols: 120, rows: 40 }))
        );
    }

    #[test]
    fn rejects_garbage() {
        assert_eq!(decode_client(&[]), None);
        assert_eq!(decode_client(&[0x12, 1, 2]), None);
        assert_eq!(decode_client(&[0x11, b'{']), None);
        assert_eq!(decode_client(&[0x7f]), None);
    }
}
