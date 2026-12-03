use agent_jsonrpc::{read_frame, Frame};
use std::io;

#[test]
fn frames_are_bounded() {
    let mut input = io::Cursor::new(b"{\"id\":1}\n0123456789ABCDEF\nlast".to_vec());
    assert_eq!(
        read_frame(&mut input, 16).unwrap(),
        Frame::Line(b"{\"id\":1}\n".to_vec())
    );
    assert_eq!(read_frame(&mut input, 16).unwrap(), Frame::TooLong);
    let mut rest = io::Cursor::new(b"last".to_vec());
    assert_eq!(
        read_frame(&mut rest, 16).unwrap(),
        Frame::Line(b"last".to_vec())
    );
    assert_eq!(read_frame(&mut rest, 16).unwrap(), Frame::End);
}
