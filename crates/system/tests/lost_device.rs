//! In a program of its own: every other test would lose its device too.

use breengel_system::gpu::{self, abi::{self, format, stream::encode}};

#[test]
fn a_lost_device_takes_its_contexts_and_resources_with_it() {
    let context = gpu::context_create_for(0).expect("a device");
    let target = gpu::target_create(format::B8G8R8A8, 8, 8).unwrap();
    let mut words = Vec::new();
    encode::begin(&mut words, target);
    encode::clear(&mut words, 0xff102030);
    assert_eq!(gpu::submit(context, &words).0, 0);
    gpu::lose_device();
    assert_eq!(gpu::submit(context, &words).0, -abi::errno::ESTALE);
    let context = gpu::context_create_for(0).expect("a new device");
    assert_eq!(gpu::submit(context, &words).0, -abi::errno::EINVAL, "its targets are gone");
}
