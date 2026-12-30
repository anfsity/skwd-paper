use super::{BufferGenerations, parse_drm_device};

#[test]
fn native_dev_t() {
    let expected = libc::makedev(226, 128);
    assert_eq!(parse_drm_device(&expected.to_ne_bytes()), Some(expected));
    assert_eq!(parse_drm_device(&[1, 2, 3]), None);
}

#[test]
fn retired_buffer_release_isolated() {
    let mut buffers = BufferGenerations::default();
    let first = buffers.rotate(2);
    assert!(!buffers.release(first));
    assert!(!buffers.retired(first));
    let second = buffers.rotate(1);
    assert!(!buffers.release(first));
    assert!(buffers.retired(first));
    assert!(!buffers.release(second));
    assert!(buffers.retired(second));
    assert!(buffers.release(buffers.current()));
}

#[test]
fn staged_generation_preserves_releases() {
    let mut buffers = BufferGenerations::default();
    let old = buffers.current();
    buffers.stage(true);
    let candidate = buffers.allocation();
    assert_ne!(candidate, old);
    assert!(buffers.release(old));
    assert!(!buffers.release(candidate));
    buffers.stage(false);
    assert_eq!(buffers.allocation(), old);
    assert!(buffers.release(old));
    assert_eq!(buffers.rotate(1), old);
    assert_eq!(buffers.current(), candidate);
    assert!(!buffers.retired(old));
    assert!(!buffers.release(old));
    assert!(buffers.retired(old));
    assert!(buffers.release(candidate));
}

fn hidden_attach(buffers: &mut BufferGenerations, free: &mut Vec<usize>, bi: usize) {
    if let Some((_, freed)) = buffers.hide((0, bi, buffers.current()))
        && !free.contains(&freed)
    {
        free.push(freed);
    }
}

#[test]
fn hidden_ring_reuses() {
    let mut buffers = BufferGenerations::default();
    let mut free = vec![0, 1];
    for _ in 0..8 {
        let bi = free.pop().expect("free buffer");
        hidden_attach(&mut buffers, &mut free, bi);
        assert!(!free.is_empty());
    }
}

#[test]
fn shown_not_freed() {
    let mut buffers = BufferGenerations::default();
    let mut free = vec![0, 1];
    let hidden = free.pop().expect("free buffer");
    hidden_attach(&mut buffers, &mut free, hidden);
    buffers.show(0);
    let next = free.pop().expect("free buffer");
    hidden_attach(&mut buffers, &mut free, next);
    assert!(free.is_empty());
}

#[test]
fn stale_hidden_kept() {
    let mut buffers = BufferGenerations::default();
    let mut free = vec![];
    hidden_attach(&mut buffers, &mut free, 1);
    buffers.rotate(1);
    hidden_attach(&mut buffers, &mut free, 0);
    assert!(free.is_empty());
}
