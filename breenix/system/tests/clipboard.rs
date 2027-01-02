//! The clipboard's requests, as the compositor reads them, and its answers.
use breengel_system::clipboard::{get_on, set_on};
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;

#[test]
fn text_goes_to_the_compositor_and_comes_back() {
    let (mut client, mut server) = UnixStream::pair().unwrap();
    let compositor = std::thread::spawn(move || {
        let mut kept = Vec::new();
        for op in [1u32, 2] {
            let mut head = [0; 24];
            server.read_exact(&mut head).unwrap();
            assert_eq!((&head[..8], &head[8..12], &head[16..]), (&b"BCLIP001"[..], &op.to_le_bytes()[..], &42u64.to_le_bytes()[..]));
            let mut text = vec![0; u32::from_le_bytes(head[12..16].try_into().unwrap()) as usize];
            server.read_exact(&mut text).unwrap();
            let answer = if op == 1 { kept = text; Vec::new() } else { kept.clone() };
            let mut reply = [0; 16];
            reply[4..8].copy_from_slice(&(answer.len() as u32).to_le_bytes());
            server.write_all(&reply).unwrap();
            server.write_all(&answer).unwrap();
        }
    });
    set_on(&mut client, 42, b"echo pasted").unwrap();
    assert_eq!(get_on(&mut client, 42).unwrap(), b"echo pasted");
    compositor.join().unwrap();
}
